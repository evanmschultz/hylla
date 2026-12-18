//! The FE HTTP route table: every JSON route over [`FeApi`] plus the
//! `settings.db` shims, built once here so the devserver and any later host
//! serve ONE table rather than two that drift.
//!
//! Adapter-free by construction: the host hands in an `Arc<dyn FeApi>` and a
//! `SettingsDb`, so this module never names a storage adapter. Transport policy
//! that is the host's — bind address, CORS — stays with the host and wraps the
//! returned [`Router`](axum::Router).
//!
//! `TrustKind` / `TrustDecision` / `OutputMode` / `ApiAuthMode` carry NO serde
//! derives, so the wire uses lowercase string tokens mapped here; an unknown
//! token is a LOUD 400 typed body, never a silent coercion (esp. `unknown`
//! never persists as a trust decision).

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, Query, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use camino::Utf8PathBuf;
use hylla_config::{AlgoModelSetting, ProviderSetting};
use hylla_model::{ArtifactRef, Scope};
use hylla_search::analytics::GraphStats;
use hylla_settings::{
    AgentRouteRow, ApiAuthMode, EventRow, GranularityError, HarnessProfile, NodeTypeGranularity,
    OutputMode, ProfileName, PromptTemplate, ProviderRowFault, ProviderSettingError, SettingsDb,
    SettingsError, TrustDecision, TrustKind, WorkbenchError, WorkbenchLayout, model_setting_key,
    strip_model_setting_prefix,
};
use hylla_storage::GraphHead;
use hylla_work::{WorkError, WorkGraph};
use hylla_workflow::{CompositeError, ValidationError, WorkflowDefinition, WorkflowPersistError};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::{
    ArchivedLaneRequest, ArtifactSummary, BoardColumnRequest, BoardTagRequest, CardAnswerRequest,
    CardArchiveRequest, CardChangeOutcome, CardDeleteOutcome, CardDeleteRequest, CardEditRequest,
    CardMoveOutcome, CardMoveRequest, CardPinRequest, CardReparentRequest, CardStyleRequest,
    EnrichmentCoverage, FeApi, FeError, FlowView, FlowViewQuery, GraphStep, GraphStepQuery,
    GraphView, GraphViewQuery, IngestRequest, IngestSummary, KanbanBoard, KanbanCardVersion,
    KanbanColumn, NodeDetail, NodeSource, NodeSourceQuery, SearchAnswer, SearchRequest,
    SubCardsRequest, WorkflowEvent, WorkflowEventPage, WorkflowStartOutcome, WorkflowStartRequest,
    card_answer::{CardAnswerError, CardAnswerRunner},
    parse_node_id,
    work_board::{
        CardChangeError, CardDeleteError, KanbanBoardError, kanban_board, kanban_card_archive,
        kanban_card_delete_settled, kanban_card_move,
    },
    workflow_start::{DeclaredRunError, WorkflowStartError, WorkflowStarter},
};

/// Everything a handler reaches. Fields private: [`RouterState::new`] is the
/// only door, so the `updated_at` donor is always a real row.
#[derive(Clone)]
pub struct RouterState {
    api: Arc<dyn FeApi>,
    /// `SettingsDb` is a cheap `Arc`-backed clone; the extra `Arc` keeps
    /// `RouterState: Clone` uniform and lets handlers borrow it freely.
    settings: Arc<SettingsDb>,
    /// A donor harness row supplying an `OffsetDateTime` value for the
    /// wire→[`HarnessProfile`] conversion: `time::OffsetDateTime` is only a
    /// TRANSITIVE dep here so its type cannot be named in this crate, yet the
    /// struct field must be initialized. `harness_upsert` overwrites
    /// `updated_at` with `now()` regardless, so any real value is correct.
    harness_ts_donor: Arc<HarnessProfile>,
    /// Serializes writers per backing store. The corpus and `settings.db` each
    /// hold ONE connection, and one connection forbids concurrent
    /// `BEGIN IMMEDIATE`: two writers racing on it surface an intermittent 500
    /// "cannot start a transaction within a transaction". ONE lock PER store,
    /// because the two conns are independent and an ingest holds the corpus for
    /// seconds: a shared lock queues every settings save behind it. Reads stay
    /// concurrent (plain SELECTs open no txn).
    corpus_write: Arc<Mutex<()>>,
    /// See `corpus_write`. The api takes this same lock for the settings rows
    /// an ingest records, via [`RouterState::with_settings_write_lock`].
    settings_write: Arc<Mutex<()>>,
    /// The work graph the board is read from.
    work: Arc<WorkGraph>,
    /// The runner an answer resumes, or why this host has none.
    card_answer: CardAnswerHost,
    /// The runner a start drives, or why this host has none.
    workflow_start: WorkflowStartHost,
    /// New files arriving in parts.
    uploads: Arc<crate::attachment_save::Uploads>,
    /// The folders open on this host, which every new attachment's folder and
    /// every file a card or an answer links must be inside. None by default.
    open_folders: Arc<crate::attachment_save::OpenFolders>,
    /// Who a move or an archive made on this host is written as, or `None`
    /// when the host names nobody.
    board_person: Option<hylla_work::Author>,
    /// The declarations a board embedding model resolves from, or `None` when
    /// the host wired none: vector and mixed board search then refuse.
    board_cascade: Option<Arc<hylla_config::Cascade>>,
    /// Where each live session holds its name, or `None` when the host
    /// declares no data root: taking a session off the board then refuses,
    /// and a card, a comment or a change of who a card goes to names no
    /// recipient as held by nobody.
    board_sessions: Option<Arc<std::path::PathBuf>>,
    /// The recovery store the page keeps unsent words in, or `None` when the
    /// host declares no data root: its routes then refuse.
    recovery: Option<Arc<hylla_recovery::Store>>,
    /// One recovery store per session a test browser names, or `None` when
    /// the host keeps none: a request naming a session then refuses.
    recovery_sessions: Option<Arc<RecoverySessions>>,
    /// The board names a test holds with no serve, or `None` when the host
    /// holds none: `/test_names_*` then refuse.
    #[cfg(feature = "devserver")]
    name_holds: Option<Arc<crate::name_holds::NameHolds>>,
}

/// The refusal of a host with no recovery store.
const NO_RECOVERY: &str =
    "this host declares no data root, so it keeps no unsent words on this device";

/// The refusal of a host that keeps no store per session.
const NO_RECOVERY_SESSIONS: &str = "this host keeps no recovery store per session, so a request naming one is refused rather than given the shared store";

/// One recovery store per named session, each in its own folder under `dir`,
/// opened when first asked for. Browsers that run at once each name their own
/// session, so no two of them ever read or overwrite each other's boxes. Every
/// session opened stays open for the host's life: each is one folder handle.
struct RecoverySessions {
    dir: std::path::PathBuf,
    open: std::sync::Mutex<std::collections::HashMap<String, Arc<hylla_recovery::Store>>>,
}

impl RecoverySessions {
    fn store(
        &self,
        session: &str,
    ) -> Result<Arc<hylla_recovery::Store>, hylla_recovery::StoreError> {
        let mut open = self
            .open
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(store) = open.get(session) {
            return Ok(store.clone());
        }
        let store = Arc::new(hylla_recovery::Store::open(
            self.dir.join(session),
            hylla_recovery::unprotected,
        )?);
        open.insert(session.to_owned(), store.clone());
        Ok(store)
    }
}

/// A session name is a folder name: short, and nothing that could name a path.
fn valid_session(session: &str) -> bool {
    (1..=64).contains(&session.len())
        && session
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Who serves `POST /card_answer` on this host.
#[derive(Clone)]
enum CardAnswerHost {
    Hosted(Arc<CardAnswerRunner>),
    /// The refusal the 501 carries, so the caller learns what the host lacks.
    NotHosted(Arc<str>),
}

/// Who serves `POST /workflow_run` on this host.
#[derive(Clone)]
enum WorkflowStartHost {
    Hosted(Arc<WorkflowStarter>),
    /// The refusal the 501 carries, so the caller learns what the host lacks.
    NotHosted(Arc<str>),
}

/// The refusal of a host that never said why it runs no workflows.
const NO_WORKFLOWS: &str = "this host runs no workflows, so no answer can resume one";

/// The refusal of a host that never said why it cannot start one.
const NO_START: &str = "this host runs no workflows, so none can be started here";

/// The refusal of a host that names nobody to write a board change as.
const NO_PERSON: &str = "this host names no person, so a board change has no one to be written as";

/// The refusal of a host that cannot tell whether a session is connected.
const NO_SESSIONS: &str = "this host declares no data root, so it cannot tell whether a session is connected, and takes none off the board";

/// The refusal of a host that holds no board name for a test.
#[cfg(feature = "devserver")]
const NO_NAME_HOLDS: &str = "this host holds no board name for a test: it declares no data root, or it is not the test dev server";

/// Why a [`RouterState`] could not be built.
#[derive(Debug, thiserror::Error)]
pub enum RouterStateError {
    /// Reading the donor row from `settings.db` failed.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// `settings.db` holds no harness profile, so no `updated_at` donor exists.
    /// Seeding is the host's decision, so this refuses rather than seeding.
    #[error("settings.db holds no harness profile; seed one before building the router state")]
    NoHarnessProfile,
}

impl RouterState {
    /// Binds `api`, `settings` and the `work` graph the board reads, capturing
    /// the `updated_at` donor from the first harness row. An empty harness table
    /// is a typed refusal.
    pub async fn new(
        api: Arc<dyn FeApi>,
        settings: SettingsDb,
        work: WorkGraph,
    ) -> Result<Self, RouterStateError> {
        let donor = settings
            .harness_list(Some(1))
            .await?
            .items
            .into_iter()
            .next()
            .ok_or(RouterStateError::NoHarnessProfile)?;
        Ok(Self {
            api,
            settings: Arc::new(settings),
            harness_ts_donor: Arc::new(donor),
            corpus_write: Arc::new(Mutex::new(())),
            settings_write: Arc::new(Mutex::new(())),
            work: Arc::new(work),
            card_answer: CardAnswerHost::NotHosted(NO_WORKFLOWS.into()),
            workflow_start: WorkflowStartHost::NotHosted(NO_START.into()),
            uploads: Arc::default(),
            open_folders: Arc::default(),
            board_person: None,
            board_cascade: None,
            board_sessions: None,
            recovery: None,
            recovery_sessions: None,
            #[cfg(feature = "devserver")]
            name_holds: None,
        })
    }

    /// Keeps the page's unsent words in `store` (`/recovery*`). Without it
    /// those routes answer 501.
    #[must_use]
    pub fn with_recovery(mut self, store: hylla_recovery::Store) -> Self {
        self.recovery = Some(Arc::new(store));
        self
    }

    /// Gives a request naming `?session=<name>` on `/recovery*` its own store
    /// in `<dir>/<name>`, so test browsers running at once never share boxes.
    /// Without it such a request answers 501.
    #[must_use]
    pub fn with_recovery_sessions(mut self, dir: std::path::PathBuf) -> Self {
        self.recovery_sessions = Some(Arc::new(RecoverySessions {
            dir,
            open: std::sync::Mutex::default(),
        }));
        self
    }

    /// Takes a session off the board only after checking, in `dir`, that it
    /// is not connected ([`hylla_config::DataDirs::board_sessions`]). Without
    /// it `POST /board_session_remove` answers 501.
    #[must_use]
    pub fn with_board_sessions(mut self, dir: std::path::PathBuf) -> Self {
        self.board_sessions = Some(Arc::new(dir));
        self
    }

    /// Serves `POST /test_names_hold` and `POST /test_names_release`, which
    /// hold board names in the board sessions folder with no serve, so a test
    /// can have many names offered. Call it after
    /// [`RouterState::with_board_sessions`]; with no folder both routes
    /// answer 501.
    #[cfg(feature = "devserver")]
    #[must_use]
    pub fn with_test_name_holds(mut self) -> Self {
        self.name_holds = self
            .board_sessions
            .as_deref()
            .map(|dir| Arc::new(crate::name_holds::NameHolds::new(dir.clone())));
        self
    }

    /// Wires the declarations board embeddings resolve their model from: the
    /// cascade the host opened its stores under, settings.db model rows
    /// included.
    #[must_use]
    pub fn with_board_cascade(mut self, cascade: hylla_config::Cascade) -> Self {
        self.board_cascade = Some(Arc::new(cascade));
        self
    }

    /// The folders open on this host. Without them every route that names a
    /// place on the computer for a new attachment refuses.
    #[must_use]
    pub fn with_open_folders(mut self, folders: crate::attachment_save::OpenFolders) -> Self {
        self.open_folders = Arc::new(folders);
        self
    }

    /// Shares `lock` with the api's own settings writes
    /// ([`crate::LiveFeApi::with_settings_write_lock`]), so both serialize on
    /// the ONE `settings.db` connection they share.
    #[must_use]
    pub fn with_settings_write_lock(mut self, lock: Arc<Mutex<()>>) -> Self {
        self.settings_write = lock;
        self
    }

    /// The lock this state's settings writes take.
    ///
    /// Public so a HOST can prove it is the SAME lock its api holds: [`Self::new`]
    /// makes a private one, and a host that never shares it fails no other test.
    #[must_use]
    pub fn settings_write_lock(&self) -> &Arc<Mutex<()>> {
        &self.settings_write
    }

    /// Serves `POST /card_answer` through `runner`. Without it the route answers 501.
    #[must_use]
    pub fn with_card_answer(mut self, runner: CardAnswerRunner) -> Self {
        self.card_answer = CardAnswerHost::Hosted(Arc::new(runner));
        self
    }

    /// Refuses `POST /card_answer` with a 501 carrying `why`: the host names what it lacks.
    #[must_use]
    pub fn without_card_answer(mut self, why: impl Into<String>) -> Self {
        self.card_answer = CardAnswerHost::NotHosted(why.into().into());
        self
    }

    /// Serves `POST /workflow_run` through `starter`. Without it the route answers 501.
    #[must_use]
    pub fn with_workflow_start(mut self, starter: WorkflowStarter) -> Self {
        self.workflow_start = WorkflowStartHost::Hosted(Arc::new(starter));
        self
    }

    /// Refuses `POST /workflow_run` with a 501 carrying `why`: the host names what it lacks.
    #[must_use]
    pub fn without_workflow_start(mut self, why: impl Into<String>) -> Self {
        self.workflow_start = WorkflowStartHost::NotHosted(why.into().into());
        self
    }

    /// Writes every move and archive made through `POST /card_move` and
    /// `POST /card_archive` as `person`. Without it both answer 501.
    #[must_use]
    pub fn with_board_person(mut self, person: hylla_work::Author) -> Self {
        self.board_person = Some(person);
        self
    }
}

/// The whole route table, state bound. Returns `Router<()>` so a host can only
/// wrap it (`.layer`) — never re-register a route under a different state.
pub fn router(state: RouterState) -> Router {
    let routes = Router::new()
        .route("/artifacts", get(list_artifacts))
        .route("/graph_view", post(graph_view))
        .route("/graph_published", post(graph_published))
        .route("/graph_open", post(graph_open))
        .route("/graph_part", post(graph_part))
        .route("/flow_view", post(flow_view))
        .route("/graph_step", post(graph_step))
        .route("/search", post(search))
        .route("/node", get(node_detail))
        .route("/node_source", post(node_source))
        .route("/graph_stats", get(graph_stats))
        .route("/graph_head", get(graph_head))
        .route("/enrichment_coverage", get(enrichment_coverage))
        .route("/ingest", post(ingest_start))
        .route("/ingest_choices", get(ingest_choices))
        .route("/ingest_type_default", post(ingest_type_default_set))
        .route("/trust_check", post(trust_check))
        .route("/trust_set", post(trust_set))
        .route("/trust_list", get(trust_list))
        .route("/trust_revoke", post(trust_revoke))
        .route(
            "/trust_requests",
            get(trust_requests_pending)
                .post(trust_request_record)
                .delete(trust_request_clear),
        )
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
        .route("/prompt_group", post(prompt_group_create))
        .route("/granularity", get(granularity_get).post(granularity_set))
        .route(
            "/model_settings",
            get(model_settings_list)
                .post(model_settings_upsert)
                .delete(model_settings_delete),
        )
        .route(
            "/provider_settings",
            get(provider_settings_list)
                .post(provider_settings_upsert)
                .delete(provider_settings_delete),
        )
        .route(
            "/ui_layout",
            get(ui_layout_get)
                .post(ui_layout_set)
                .delete(ui_layout_reset),
        )
        .route(
            "/routes",
            get(routes_list).post(routes_set).delete(routes_delete),
        )
        .route("/shipped_differences", get(shipped_differences))
        .route("/shipped_reset", post(shipped_reset))
        .route("/workflow", get(workflow_list).post(workflow_upsert))
        .route("/workflow_def", get(workflow_get))
        .route("/workflow_events", get(workflow_events))
        .route("/workflow_run", post(workflow_run_route))
        .route("/kanban_board", get(kanban_board_route))
        .route("/kanban_board_mark", get(kanban_board_mark_route))
        .route("/kanban_card", get(kanban_card_route))
        .route("/kanban_card_graph", get(kanban_card_graph_route))
        .route("/kanban_board_graph", get(kanban_board_graph_route))
        .route("/kanban_board_since", post(kanban_board_since_route))
        .route("/kanban_archived", post(kanban_archived_route))
        .route("/board_sync_settings", get(board_sync_settings_route))
        .route("/board_columns", get(board_columns_route))
        .route("/board_search", post(board_search_route))
        .route("/board_search_retry", post(board_search_retry_route))
        .route(
            "/board_delivery_settings",
            get(board_delivery_settings_get).post(board_delivery_settings_set),
        )
        .route(
            "/board_search_settings",
            get(board_search_settings_get).post(board_search_settings_set),
        )
        .route("/attachment", get(attachment_route))
        .route("/link_read", get(link_read_route))
        .route("/link_probe", post(link_probe_route))
        .route("/link_candidates", post(link_candidates_route))
        .route("/link_status", get(link_status_route))
        .route(
            "/attachment_trust",
            get(attachment_trust_route).post(attachment_trust_set_route),
        )
        .route("/file_trust_list", get(file_trust_list))
        .route("/file_trust_revoke", post(file_trust_revoke))
        .route("/attachment_limits", get(attachment_limits_get))
        .route("/attachment_limits_set", post(attachment_limits_set))
        .route("/concept_analogy_policy", get(concept_analogy_policy_get))
        .route(
            "/concept_analogy_policy_set",
            post(concept_analogy_policy_set),
        )
        .route("/card_answer", post(card_answer_route))
        .route("/card_delete", post(card_delete_route))
        .route("/attachment_place", get(attachment_place_route))
        .route(
            "/attachment_place_choose",
            post(attachment_place_choose_route),
        )
        .route(
            "/open_project",
            get(open_project_route).post(open_project_set_route),
        )
        // The size limit is the declared one, read per request in the handler.
        .route(
            "/attachment_save",
            post(attachment_save_route).layer(axum::extract::DefaultBodyLimit::disable()),
        )
        .route("/card_attach", post(card_attach_route))
        .route("/card_create", post(card_create_route))
        .route("/card_comment", post(card_comment_route))
        .route("/markup_copy", post(markup_copy_route))
        .route("/markup_copy_now", get(markup_copy_now_route))
        .route("/card_move", post(card_move_route))
        .route("/card_archive", post(card_archive_route))
        .route("/card_restore", post(card_restore_route))
        .route("/card_pin", post(card_pin_route))
        .route("/card_edit", post(card_edit_route))
        .route("/card_style", post(card_style_route))
        .route("/card_reparent", post(card_reparent_route))
        .route("/card_history", get(card_history_route))
        .route("/board_column", post(board_column_route))
        .route("/board_archived_lane", post(board_archived_lane_route))
        .route("/board_sub_cards", post(board_sub_cards_route))
        .route("/board_session_remove", post(board_session_remove_route))
        .route("/recovery", get(recovery_load))
        .route("/recovery_write", post(recovery_write))
        .route("/recovery_delete", post(recovery_delete))
        .route("/board_sessions", get(board_sessions_get))
        .route("/board_sessions_set", post(board_sessions_set))
        .route("/board_tag", post(board_tag_route))
        .route("/draft_get", post(draft_get_route))
        .route("/draft_save", post(draft_save_route))
        .route("/draft_clear", post(draft_clear_route));
    // Only the test dev server may take a name's lock with no serve.
    #[cfg(feature = "devserver")]
    let routes = routes
        .route("/test_names_hold", post(test_names_hold_route))
        .route("/test_names_release", post(test_names_release_route));
    routes.with_state(state)
}

/// `{ "names": [...] }` for `POST /test_names_hold` and
/// `POST /test_names_release`, and their answer.
#[cfg(feature = "devserver")]
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TestNames {
    names: Vec<String>,
}

#[cfg(feature = "devserver")]
impl From<crate::name_holds::NameHoldError> for SettingsHttpError {
    fn from(e: crate::name_holds::NameHoldError) -> Self {
        use crate::name_holds::NameHoldError;
        use hylla_settings::BoardNameClaimError;
        match e {
            NameHoldError::InvalidName { .. }
            | NameHoldError::Claim(
                BoardNameClaimError::InvalidName { .. } | BoardNameClaimError::Person { .. },
            ) => SettingsHttpError::Bad(e.to_string()),
            NameHoldError::Claim(
                BoardNameClaimError::Taken { .. }
                | BoardNameClaimError::HeldByRecord { .. }
                | BoardNameClaimError::IdentityChanged { .. }
                | BoardNameClaimError::NamesChanging { .. },
            ) => SettingsHttpError::Conflict(e.to_string()),
            NameHoldError::Settings(inner) => SettingsHttpError::Settings(inner),
            NameHoldError::Claim(
                BoardNameClaimError::Io { .. } | BoardNameClaimError::Store { .. },
            ) => SettingsHttpError::Internal(e.to_string()),
        }
    }
}

/// `POST /test_names_hold`: holds each name and binds it, as a starting
/// serve does, and answers the names held.
#[cfg(feature = "devserver")]
async fn test_names_hold_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<TestNames>,
) -> Result<Json<TestNames>, SettingsHttpError> {
    let holds = state
        .name_holds
        .clone()
        .ok_or_else(|| SettingsHttpError::NotHosted(NO_NAME_HOLDS.to_owned()))?;
    // The bind writes settings.db; holding the lock for the whole call also
    // runs one hold at a time, so two never claim the same new name.
    let _guard = state.settings_write.lock().await;
    Ok(Json(TestNames {
        names: holds.hold(&state.settings, &req.names).await?,
    }))
}

/// `POST /test_names_release`: lets go of each name held here and answers
/// the names let go. Each stays bound, as an ended serve's does.
#[cfg(feature = "devserver")]
async fn test_names_release_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<TestNames>,
) -> Result<Json<TestNames>, SettingsHttpError> {
    let holds = state
        .name_holds
        .clone()
        .ok_or_else(|| SettingsHttpError::NotHosted(NO_NAME_HOLDS.to_owned()))?;
    // Runs in turn with hold, so a hold never answers a name let go mid-call.
    let _guard = state.settings_write.lock().await;
    Ok(Json(TestNames {
        names: holds.release(&req.names),
    }))
}

impl From<crate::drafts::DraftApiError> for SettingsHttpError {
    fn from(e: crate::drafts::DraftApiError) -> Self {
        match e {
            crate::drafts::DraftApiError::Refused { reason, .. } => SettingsHttpError::Bad(reason),
            crate::drafts::DraftApiError::Work(inner) => {
                SettingsHttpError::Internal(inner.to_string())
            }
        }
    }
}

/// `POST /draft_get`: the person's draft of a comment or an answer.
async fn draft_get_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<crate::drafts::DraftTargetRequest>,
) -> Result<Json<Option<crate::drafts::KanbanDraft>>, SettingsHttpError> {
    board_person(&state)?;
    Ok(Json(
        crate::drafts::kanban_draft_get(&state.work, &req).await?,
    ))
}

/// `POST /draft_save`: the person saves a draft over the version read.
async fn draft_save_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<crate::drafts::DraftSaveRequest>,
) -> Result<Json<crate::drafts::DraftSaveOutcome>, SettingsHttpError> {
    board_person(&state)?;
    let cascade = state.board_cascade.as_deref().ok_or_else(|| {
        SettingsHttpError::NotHosted(
            "this host holds no work.limits declaration, so no draft can be saved".to_owned(),
        )
    })?;
    let limits = hylla_work::WorkLimits::resolve(cascade)
        .map_err(|e| SettingsHttpError::Internal(e.to_string()))?;
    Ok(Json(
        crate::drafts::kanban_draft_save(&state.work, &limits, req).await?,
    ))
}

/// `POST /draft_clear`: the person's draft was sent or thrown away.
async fn draft_clear_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<crate::drafts::DraftClearRequest>,
) -> Result<Json<crate::drafts::DraftClearOutcome>, SettingsHttpError> {
    board_person(&state)?;
    Ok(Json(
        crate::drafts::kanban_draft_clear(&state.work, &req).await?,
    ))
}

async fn list_artifacts(
    State(state): State<RouterState>,
) -> Result<Json<Vec<ArtifactSummary>>, FeError> {
    Ok(Json(state.api.list_artifacts().await?))
}

// The browser's desktop bridge consumes the same bytes as native IPC.
async fn graph_published(
    State(state): State<RouterState>,
    WireJson(artifact): WireJson<ArtifactRef>,
) -> Result<Json<GraphHead>, (StatusCode, String)> {
    state
        .api
        .graph_published(artifact)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn graph_open(
    State(state): State<RouterState>,
    WireJson(query): WireJson<GraphViewQuery>,
) -> Result<Vec<u8>, (StatusCode, String)> {
    state
        .api
        .graph_open(query)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GraphPart {
    token: String,
    offset: usize,
}

async fn graph_part(
    State(state): State<RouterState>,
    WireJson(part): WireJson<GraphPart>,
) -> Result<Vec<u8>, (StatusCode, String)> {
    state
        .api
        .graph_part(part.token, part.offset)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn graph_view(
    State(state): State<RouterState>,
    Json(q): Json<GraphViewQuery>,
) -> Result<Json<GraphView>, FeError> {
    Ok(Json(state.api.graph_view(q).await?))
}

/// `WireJson`: an unknown key, inside `request` too, is the typed 400 naming it.
async fn flow_view(
    State(state): State<RouterState>,
    WireJson(q): WireJson<FlowViewQuery>,
) -> Result<Json<FlowView>, FeError> {
    Ok(Json(state.api.flow_view(q).await?))
}

/// `WireJson`: an unknown key, inside `request` too, is the typed 400 naming it.
async fn graph_step(
    State(state): State<RouterState>,
    WireJson(q): WireJson<GraphStepQuery>,
) -> Result<Json<GraphStep>, FeError> {
    Ok(Json(state.api.graph_step(q).await?))
}

/// `WireJson`: an unknown key is the typed 400 naming it.
async fn node_source(
    State(state): State<RouterState>,
    WireJson(q): WireJson<NodeSourceQuery>,
) -> Result<Json<NodeSource>, FeError> {
    Ok(Json(state.api.node_source(q).await?))
}

/// `WireJson`, not bare `Json`: a body naming a key this surface cannot honour
/// must come back as the typed 400 naming it, never axum's plaintext 422 and
/// never the silent drop a permissive deserializer produces.
async fn search(
    State(state): State<RouterState>,
    WireJson(q): WireJson<SearchRequest>,
) -> Result<Json<SearchAnswer>, FeError> {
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
    State(state): State<RouterState>,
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
    State(state): State<RouterState>,
    Query(params): Query<ScopeParams>,
) -> Result<Json<GraphStats>, FeError> {
    Ok(Json(state.api.graph_stats(params.scope()?).await?))
}

/// `GET /graph_head`: the cheap O(1) live-growth poll marker. Same
/// `ScopeParams` shape as `/graph_stats` (both absent = corpus scope). The FE
/// polls this and refetches `/graph_view` only when the returned
/// [`GraphHead`] changes — catching out-of-process ingests a
/// process-lifetime status signal would miss.
async fn graph_head(
    State(state): State<RouterState>,
    Query(params): Query<ScopeParams>,
) -> Result<Json<GraphHead>, FeError> {
    Ok(Json(state.api.graph_head(params.scope()?).await?))
}

async fn enrichment_coverage(
    State(state): State<RouterState>,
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

/// [`EventRow`] → serde-pure [`WorkflowEvent`]. Lives behind the `router`
/// feature so the default contract build keeps no `hylla-settings` dep.
/// `payload` is moved as a first-class JSON value — no re-encode, so it
/// round-trips byte-exact.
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
        caused_by: row.caused_by,
    }
}

/// Core of `GET /workflow_events`: drains `events_after` and maps rows to the
/// wire shape. Factored out of the axum handler so the co-located test can
/// exercise it against a real in-memory `SettingsDb` without constructing a
/// full `RouterState`. `truncated` propagates the storage no-silent-cap signal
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
/// log as a cursor-paged JSON stream. The FE replays with `after="0"` then polls
/// with the last-seen `id`; `run_id` isolates one run's stream; `limit` reports
/// `truncated` loud (never a silent cap).
async fn workflow_events(
    State(state): State<RouterState>,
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

/// `GET /kanban_board`: the board read from the work graph, columns from the
/// declaration in declared order.
async fn kanban_board_route(
    State(state): State<RouterState>,
) -> Result<Json<KanbanBoard>, SettingsHttpError> {
    Ok(Json(
        kanban_board(
            &state.work,
            &state.settings,
            state
                .board_sessions
                .as_deref()
                .map(std::path::PathBuf::as_path),
            state.board_person.as_ref(),
        )
        .await?,
    ))
}

/// `GET /kanban_board_mark`: what a board reader polls; it moves whenever
/// `/kanban_board` would answer differently.
async fn kanban_board_mark_route(
    State(state): State<RouterState>,
) -> Result<Json<crate::dto::KanbanBoardMark>, SettingsHttpError> {
    Ok(Json(
        crate::work_board::kanban_board_mark(
            &state.work,
            &state.settings,
            state
                .board_sessions
                .as_deref()
                .map(std::path::PathBuf::as_path),
        )
        .await?,
    ))
}

#[derive(Deserialize)]
struct CardQuery {
    /// `card_id` is the name the Tauri command's argument takes, so one
    /// client call reaches the card on either leg.
    #[serde(alias = "card_id")]
    id: String,
}

/// `GET /kanban_card?id=`: one card as the board shows it; both halves empty
/// when it is not on the board. The id of a node that is not a card is a 400.
async fn kanban_card_route(
    State(state): State<RouterState>,
    Query(q): Query<CardQuery>,
) -> Result<Json<crate::dto::KanbanCardRead>, SettingsHttpError> {
    Ok(Json(
        crate::work_board::kanban_card_now(&state.work, &state.settings, &q.id).await?,
    ))
}

/// `GET /kanban_card_graph?id=`: one card and the cards around it, as the
/// person sees them; `null` when no card the person sees holds the id. The id
/// of a node that is not a card is a 400, as `/kanban_card` answers it.
async fn kanban_card_graph_route(
    State(state): State<RouterState>,
    Query(q): Query<CardQuery>,
) -> Result<Json<Option<crate::dto::KanbanCardGraph>>, SettingsHttpError> {
    Ok(Json(
        crate::work_board::kanban_card_graph(&state.work, &state.settings, &q.id).await?,
    ))
}

#[derive(Deserialize)]
struct BoardGraphQuery {
    /// `includeArchived` is the name the Tauri command's argument takes, so
    /// one client call asks the same on either leg.
    #[serde(default, alias = "includeArchived")]
    include_archived: bool,
}

/// `GET /kanban_board_graph?include_archived=`: every card of the board the
/// person sees and the edges between them; archived cards only when asked.
async fn kanban_board_graph_route(
    State(state): State<RouterState>,
    Query(q): Query<BoardGraphQuery>,
) -> Result<Json<crate::dto::KanbanBoardGraph>, SettingsHttpError> {
    Ok(Json(
        crate::work_board::kanban_board_graph(&state.work, &state.settings, q.include_archived)
            .await?,
    ))
}

/// `POST /kanban_board_since`: what changed on the board after the reader's
/// `since`, thread texts left for `/kanban_card`.
async fn kanban_board_since_route(
    State(state): State<RouterState>,
    Json(request): Json<crate::dto::KanbanBoardSinceRequest>,
) -> Result<Json<crate::dto::KanbanBoardChanges>, SettingsHttpError> {
    Ok(Json(
        crate::board_sync::kanban_board_since(
            &state.work,
            &state.settings,
            state
                .board_sessions
                .as_deref()
                .map(std::path::PathBuf::as_path),
            state.board_person.as_ref(),
            &request,
        )
        .await?,
    ))
}

/// `POST /kanban_archived`: one page of the Archived lane, read only when the
/// lane is opened.
async fn kanban_archived_route(
    State(state): State<RouterState>,
    Json(request): Json<crate::dto::KanbanArchivedRequest>,
) -> Result<Json<crate::dto::KanbanArchivedPage>, SettingsHttpError> {
    Ok(Json(
        crate::board_sync::kanban_archived(&state.work, &state.settings, request.cursor.as_deref())
            .await?,
    ))
}

/// `GET /board_sync_settings`: how a board view keeps up, as declared.
async fn board_sync_settings_route(
    State(state): State<RouterState>,
) -> Result<Json<crate::dto::BoardSyncDecl>, SettingsHttpError> {
    Ok(Json(
        crate::board_sync::board_sync_decl(&state.settings).await?,
    ))
}

/// `GET /board_columns`: the declared columns in declared order, read from
/// settings.db alone, for a surface that needs no card.
async fn board_columns_route(
    State(state): State<RouterState>,
) -> Result<Json<Vec<crate::dto::KanbanColumn>>, SettingsHttpError> {
    Ok(Json(
        crate::board_delivery::board_columns(&state.settings).await?,
    ))
}

#[derive(Deserialize)]
struct AttachmentQuery {
    id: String,
}

/// `GET /attachment?id=`: one attachment's bytes, by attachment id only, with
/// its recorded media type. A file gone, changed since it was attached, or
/// over the declared size limit, or no limit declared at all, is a 409 naming
/// which, never other bytes. A
/// refusal's body is the desktop's own words: `error` names the file, and
/// `detail` holds the path.
async fn attachment_route(
    State(state): State<RouterState>,
    Query(q): Query<AttachmentQuery>,
) -> Result<Response, SettingsHttpError> {
    match crate::work_board::attachment_read(&state.work, &state.settings, &q.id).await {
        Ok((meta, bytes)) => {
            let media = HeaderValue::from_str(&meta.media_type)
                .map_err(|e| SettingsHttpError::Internal(e.to_string()))?;
            Ok(([(header::CONTENT_TYPE, media)], bytes).into_response())
        }
        Err(e) => attachment_refused(e),
    }
}

/// `GET /link_read?id=`: what a linked file reads as by its pin, by
/// attachment id only, without its bytes, which `GET /attachment` serves
/// from the same pin. A file the owner has not trusted answers its facts
/// with nothing read.
async fn link_read_route(
    State(state): State<RouterState>,
    Query(q): Query<AttachmentQuery>,
) -> Result<Response, SettingsHttpError> {
    match crate::work_board::link_read(&state.work, &state.settings, &q.id).await {
        Ok(read) => Ok(Json(read).into_response()),
        Err(e) => attachment_refused(e),
    }
}

/// `POST /link_probe`: what linking a file would pin, read by the line
/// chooser before the person picks lines; nothing is written. The file is a
/// path the caller names, so one outside the open folders is refused first.
async fn link_probe_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<crate::dto::LinkProbeRequest>,
) -> Response {
    if let Err(refusal) = crate::attachment_save::files_inside_open_folders(
        |real| state.open_folders.contains(real),
        std::slice::from_ref(&req.path),
    ) {
        return outside_open_folders(refusal);
    }
    match crate::card_write::link_probe(&state.work, &state.settings, req).await {
        Ok(probe) => Json(probe).into_response(),
        Err(e) => write_refused(&e),
    }
}

/// `POST /link_candidates`: one page of what the `[[` picker may offer,
/// saying where it starts and how many match in all.
async fn link_candidates_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<crate::links::LinkCandidatesRequest>,
) -> Result<Response, SettingsHttpError> {
    crate::links::link_candidates(&state.work, &state.settings, req)
        .await
        .map(|page| Json(page).into_response())
        .map_err(links_refused)
}

#[derive(serde::Deserialize)]
struct LinkStatusQuery {
    card_id: String,
}

/// `GET /link_status?card_id=`: whether each file linked on a card changed
/// since its link, computed now; a file not trusted is read for nothing.
async fn link_status_route(
    State(state): State<RouterState>,
    Query(q): Query<LinkStatusQuery>,
) -> Result<Response, SettingsHttpError> {
    crate::links::link_status(&state.work, &state.settings, &q.card_id)
        .await
        .map(|status| Json(status).into_response())
        .map_err(links_refused)
}

fn links_refused(e: crate::links::LinksError) -> SettingsHttpError {
    use crate::links::LinksError as E;
    match e {
        E::NotACard { .. } => SettingsHttpError::NotFound(e.to_string()),
        E::EmptyPage | E::BadCursor { .. } | E::NoCardChosen | E::NotAColumn { .. } => {
            SettingsHttpError::Bad(e.to_string())
        }
        // A declared frame the reader can widen, never a server fault.
        E::PageTooSmall { .. } => SettingsHttpError::Conflict(e.to_string()),
        E::Settings(inner) => SettingsHttpError::Settings(inner),
        E::Files { .. } | E::Encode { .. } | E::Board(_) | E::Work(_) => {
            SettingsHttpError::Internal(e.to_string())
        }
    }
}

/// A refused attachment call as the person reads it: the status says whose
/// it is to fix, and the body is the desktop's own words, `error` naming the
/// file and `detail` holding its path.
fn attachment_refused(e: KanbanBoardError) -> Result<Response, SettingsHttpError> {
    use hylla_work::WorkError as W;
    let status = match &e {
        KanbanBoardError::Work(W::UnknownAttachment { .. }) => StatusCode::NOT_FOUND,
        KanbanBoardError::Work(
            W::AttachmentGone { .. }
            | W::AttachmentChanged { .. }
            | W::AttachmentRefused { .. }
            | W::AttachmentTooLarge { .. }
            | W::AttachmentPath { .. }
            | W::Link(hylla_work::LinkError::RevisionUnavailable { .. }),
        ) => StatusCode::CONFLICT,
        // A settings gap the reader can fix, refused in the same words the
        // desktop app shows, never a server fault.
        KanbanBoardError::AttachmentLimitsUndeclared => StatusCode::CONFLICT,
        // Not a fault: the owner has not said yes. The body carries what the
        // prompt shows.
        KanbanBoardError::AttachmentUntrusted(_) => StatusCode::FORBIDDEN,
        _ => return Err(e.into()),
    };
    let refusal = crate::work_board::attachment_refusal(&e);
    Ok((status, Json(refusal)).into_response())
}

/// `{ "id", "decision": "trusted|denied" }` for `POST /attachment_trust`.
#[derive(Deserialize)]
struct AttachmentTrustReq {
    id: String,
    decision: String,
}

/// `POST /attachment_trust`: the owner's answer about one linked file, named
/// by attachment id only. Answers the file's facts with its new state. An
/// unknown id is a 404; a `decision` outside the two is a 400 before any write.
async fn attachment_trust_set_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<AttachmentTrustReq>,
) -> Result<Response, SettingsHttpError> {
    let decision =
        crate::work_board::owner_decision(&req.decision).map_err(SettingsHttpError::Bad)?;
    let _write = state.settings_write.lock().await;
    match crate::work_board::attachment_trust_set(&state.work, &state.settings, &req.id, decision)
        .await
    {
        Ok(trust) => Ok(Json(trust).into_response()),
        Err(e) => attachment_refused(e),
    }
}

/// `GET /attachment_trust?id=`: what Hylla knows about one linked file as it
/// is now, and whether the owner trusts it, by attachment id only. An unknown
/// id is a 404; a file gone or over the limit a 409 in the desktop's words.
async fn attachment_trust_route(
    State(state): State<RouterState>,
    Query(q): Query<AttachmentQuery>,
) -> Result<Response, SettingsHttpError> {
    match crate::work_board::attachment_trust(&state.work, &state.settings, &q.id).await {
        Ok(trust) => Ok(Json(trust).into_response()),
        Err(e) => attachment_refused(e),
    }
}

/// `GET /file_trust_list`: every stored file decision, fully drained.
async fn file_trust_list(
    State(state): State<RouterState>,
) -> Result<Json<Vec<crate::work_board::FileTrustRow>>, SettingsHttpError> {
    Ok(Json(
        crate::work_board::file_trust_rows(&state.settings).await?,
    ))
}

/// `POST /file_trust_revoke { path }`: removes the decision stored for exactly
/// `path`, so the next open asks. Answers `true` when one existed.
async fn file_trust_revoke(
    State(state): State<RouterState>,
    WireJson(req): WireJson<TrustCheckReq>,
) -> Result<Json<bool>, SettingsHttpError> {
    let _write = state.settings_write.lock().await;
    Ok(Json(
        state.settings.file_trust_revoke(req.path.as_str()).await?,
    ))
}

/// `POST /board_search`: one search over the board, under the declared
/// `board.search` setting.
async fn board_search_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<crate::board_search::BoardSearchRequest>,
) -> Result<Json<crate::board_search::BoardSearchAnswer>, BoardSearchHttpError> {
    let cascade = state.board_cascade.as_deref();
    Ok(Json(match &state.card_answer {
        CardAnswerHost::Hosted(runner) => {
            crate::board_search::board_search_hosted(
                &state.work,
                &state.settings,
                cascade,
                runner,
                req,
            )
            .await?
        }
        CardAnswerHost::NotHosted(_) => {
            crate::board_search::board_search(&state.work, &state.settings, cascade, req).await?
        }
    }))
}

/// `POST /board_search_retry`: the person's "Try again" after meaning search
/// failed to get ready. Answers at once; the index is tried in the
/// background, and the next search says how it went.
async fn board_search_retry_route(
    State(state): State<RouterState>,
) -> Result<Json<serde_json::Value>, SettingsHttpError> {
    match &state.card_answer {
        CardAnswerHost::Hosted(runner) => {
            runner.retry_meaning_index();
            Ok(Json(serde_json::json!({ "retrying": true })))
        }
        CardAnswerHost::NotHosted(why) => Err(SettingsHttpError::NotHosted(why.to_string())),
    }
}

/// `GET /board_search_settings`: `{ "settings": { … } | null }`.
async fn board_search_settings_get(
    State(state): State<RouterState>,
) -> Result<Json<serde_json::Value>, BoardSearchHttpError> {
    let settings = crate::board_search::board_search_settings(&state.settings).await?;
    Ok(Json(serde_json::json!({ "settings": settings })))
}

/// `POST /board_search_settings`: declares the setting; turning embeddings on
/// checks the model and makes the board's vector index before writing; an
/// omitted `embed_comments` keeps the stored value. The answer is the row
/// read back.
async fn board_search_settings_set(
    State(state): State<RouterState>,
    WireJson(req): WireJson<hylla_settings::BoardSearchChange>,
) -> Result<Json<hylla_settings::BoardSearchSettings>, BoardSearchHttpError> {
    let _write = state.settings_write.lock().await;
    Ok(Json(
        crate::board_search::board_search_settings_set(
            &state.work,
            &state.settings,
            state.board_cascade.as_deref(),
            req,
        )
        .await?,
    ))
}

impl From<crate::board_search::BoardSearchRefusal> for SettingsHttpError {
    fn from(e: crate::board_search::BoardSearchRefusal) -> Self {
        use crate::board_search::BoardSearchRefusal as E;
        match e {
            E::Settings(inner) => SettingsHttpError::Settings(*inner),
            E::Work(ref inner) if matches!(**inner, WorkError::SearchCursorStale { .. }) => {
                SettingsHttpError::Conflict(e.to_string())
            }
            e if e.is_caller_error() => SettingsHttpError::Bad(e.to_string()),
            e => SettingsHttpError::Internal(e.to_string()),
        }
    }
}

/// A board search refusal on the devserver: the status the settings routes
/// give it, and the body every host sends for it
/// ([`crate::board_search::BoardSearchRefusalWire`]), so the front end reads
/// one shape on every host. A refusal of the setting itself keeps the body
/// its own path gives it.
struct BoardSearchHttpError {
    refusal: crate::board_search::BoardSearchRefusal,
    wire: crate::board_search::BoardSearchRefusalWire,
}

impl From<crate::board_search::BoardSearchRefusal> for BoardSearchHttpError {
    fn from(refusal: crate::board_search::BoardSearchRefusal) -> Self {
        let wire = crate::board_search::BoardSearchRefusalWire::from(&refusal);
        Self { refusal, wire }
    }
}

impl From<crate::board_search::BoardSearchSettingsRefusal> for BoardSearchHttpError {
    fn from(e: crate::board_search::BoardSearchSettingsRefusal) -> Self {
        let wire = crate::board_search::BoardSearchRefusalWire::from(&e);
        Self { refusal: e.0, wire }
    }
}

impl IntoResponse for BoardSearchHttpError {
    fn into_response(self) -> Response {
        let (parts, _) = SettingsHttpError::from(self.refusal)
            .into_response()
            .into_parts();
        (parts, Json(self.wire)).into_response()
    }
}

/// The board attachment size limit on the wire; `max_bytes` is absent from
/// the `GET` answer's `limits` when none is declared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AttachmentLimitsWire {
    max_bytes: u64,
}

/// `GET /attachment_limits`: `{ "limits": { "max_bytes" } | null }`.
async fn attachment_limits_get(
    State(state): State<RouterState>,
) -> Result<Json<serde_json::Value>, SettingsHttpError> {
    let limits = state
        .settings
        .attachment_limits()
        .await?
        .map(|l| AttachmentLimitsWire {
            max_bytes: l.max_bytes.get(),
        });
    Ok(Json(serde_json::json!({ "limits": limits })))
}

/// `POST /attachment_limits_set { "max_bytes" }`: a zero is a 400 before any
/// write; the answer is the row read back.
async fn attachment_limits_set(
    State(state): State<RouterState>,
    WireJson(req): WireJson<AttachmentLimitsWire>,
) -> Result<Json<AttachmentLimitsWire>, SettingsHttpError> {
    let max_bytes = std::num::NonZeroU64::new(req.max_bytes)
        .ok_or_else(|| SettingsHttpError::Bad("max_bytes must be greater than zero".into()))?;
    let _write = state.settings_write.lock().await;
    state
        .settings
        .attachment_limits_set(&hylla_settings::AttachmentLimits { max_bytes })
        .await?;
    let stored = state.settings.attachment_limits().await?.ok_or_else(|| {
        SettingsHttpError::Internal("the attachment limit is absent after a write".into())
    })?;
    Ok(Json(AttachmentLimitsWire {
        max_bytes: stored.max_bytes.get(),
    }))
}

/// `GET /concept_analogy_policy`: the per-model concept-link thresholds and
/// budget, or `null` when none is declared (Hylla ships none) — the body is
/// exactly what the Tauri command answers.
async fn concept_analogy_policy_get(
    State(state): State<RouterState>,
) -> Result<Json<Option<hylla_config::ConceptAnalogyPolicy>>, SettingsHttpError> {
    Ok(Json(state.settings.concept_analogy_policy().await?))
}

/// The body of `POST /concept_analogy_policy_set`: the whole row to store and
/// the row the writer read, `null` for none. Both are required, so a writer
/// cannot leave out what it read.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ConceptAnalogyPolicySetBody {
    policy: serde_json::Value,
    expected: serde_json::Value,
}

/// `POST /concept_analogy_policy_set { "policy", "expected" }`: the whole row,
/// checked by the one reader every host uses; a refused row is a 400, and a
/// row changed since `expected` was read is a 409 carrying
/// `"changed_elsewhere": true`. Either writes nothing. The answer is the
/// policy as stored.
async fn concept_analogy_policy_set(
    State(state): State<RouterState>,
    WireJson(body): WireJson<ConceptAnalogyPolicySetBody>,
) -> Result<Json<hylla_config::ConceptAnalogyPolicy>, SettingsHttpError> {
    let _write = state.settings_write.lock().await;
    Ok(Json(
        state
            .settings
            .concept_analogy_policy_set(body.policy, body.expected)
            .await?,
    ))
}

async fn board_delivery_settings_get(
    State(state): State<RouterState>,
) -> Result<Json<serde_json::Value>, SettingsHttpError> {
    let settings = crate::board_delivery::board_delivery_settings(&state.settings).await?;
    Ok(Json(serde_json::json!({ "settings": settings })))
}

async fn board_delivery_settings_set(
    State(state): State<RouterState>,
    WireJson(settings): WireJson<hylla_settings::BoardDeliverySettings>,
) -> Result<Json<hylla_settings::BoardDeliverySettings>, SettingsHttpError> {
    let _write = state.settings_write.lock().await;
    Ok(Json(
        crate::board_delivery::board_delivery_settings_set(&state.settings, &settings).await?,
    ))
}

/// `GET /board_sessions`: how many days a session stays in the recipient
/// picker, `{"sessions": null}` when none is declared.
async fn board_sessions_get(
    State(state): State<RouterState>,
) -> Result<Json<serde_json::Value>, SettingsHttpError> {
    let sessions = state.settings.board_sessions().await?;
    Ok(Json(serde_json::json!({ "sessions": sessions })))
}

/// `POST /board_sessions_set { "shown_days" }`: a window of no days is a 400
/// before any write; the answer is the row read back.
async fn board_sessions_set(
    State(state): State<RouterState>,
    WireJson(req): WireJson<hylla_settings::BoardSessions>,
) -> Result<Json<hylla_settings::BoardSessions>, SettingsHttpError> {
    let _write = state.settings_write.lock().await;
    Ok(Json(
        crate::board_control::board_sessions_set(&state.settings, &req).await?,
    ))
}

/// `POST /card_delete`: the developer deletes a board card with its thread.
async fn card_delete_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<CardDeleteRequest>,
) -> Result<Json<CardDeleteOutcome>, SettingsHttpError> {
    Ok(Json(
        kanban_card_delete_settled(
            &state.work,
            &state.settings,
            &req.card_id,
            &req.card_version,
            &req.thread,
        )
        .await?,
    ))
}

/// The person a board change on this host is written as.
fn board_person(state: &RouterState) -> Result<hylla_work::Author, SettingsHttpError> {
    state
        .board_person
        .clone()
        .ok_or_else(|| SettingsHttpError::NotHosted(NO_PERSON.to_owned()))
}

/// `POST /card_move`: the person moves a board card to a declared column, at a
/// place in its order when given.
async fn card_move_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<CardMoveRequest>,
) -> Result<Json<CardMoveOutcome>, SettingsHttpError> {
    let person = board_person(&state)?;
    Ok(Json(
        kanban_card_move(
            &state.work,
            &state.settings,
            &req.card_id,
            &req.card_version,
            &req.column,
            req.position,
            person,
        )
        .await?,
    ))
}

/// `POST /card_archive`: the person takes a board card off the board.
async fn card_archive_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<CardArchiveRequest>,
) -> Result<Json<CardChangeOutcome>, SettingsHttpError> {
    let person = board_person(&state)?;
    Ok(Json(
        kanban_card_archive(
            &state.work,
            &state.settings,
            &req.card_id,
            &req.card_version,
            true,
            person,
        )
        .await?,
    ))
}

/// `POST /card_restore`: the person brings an archived card back to its
/// column.
async fn card_restore_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<CardArchiveRequest>,
) -> Result<Json<CardChangeOutcome>, SettingsHttpError> {
    let person = board_person(&state)?;
    Ok(Json(
        kanban_card_archive(
            &state.work,
            &state.settings,
            &req.card_id,
            &req.card_version,
            false,
            person,
        )
        .await?,
    ))
}

/// `POST /card_pin`: the person pins a card to the top of its column, or
/// unpins it.
async fn card_pin_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<CardPinRequest>,
) -> Result<Json<CardChangeOutcome>, SettingsHttpError> {
    let person = board_person(&state)?;
    Ok(Json(
        crate::board_control::kanban_card_pin(&state.work, &state.settings, &req, person).await?,
    ))
}

/// `POST /card_edit`: the person changes a card's title or text.
async fn card_edit_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<CardEditRequest>,
) -> Result<Response, SettingsHttpError> {
    if let Err(refusal) = crate::attachment_save::files_inside_open_folders(
        |real| state.open_folders.contains(real),
        &req.sent_paths(),
    ) {
        return Ok(outside_open_folders(refusal));
    }
    let person = board_person(&state)?;
    let cascade = state.board_cascade.as_deref().ok_or_else(|| {
        SettingsHttpError::NotHosted(
            "this host holds no work.limits declaration, so no edit can be sized".to_owned(),
        )
    })?;
    let limits = hylla_work::WorkLimits::resolve(cascade)
        .map_err(|e| SettingsHttpError::Internal(e.to_string()))?;
    Ok(Json(
        crate::board_control::kanban_card_edit_with_locks(
            &state.work,
            &state.settings,
            state
                .board_sessions
                .as_deref()
                .map(std::path::PathBuf::as_path),
            &limits,
            req,
            person,
        )
        .await?,
    )
    .into_response())
}

/// `POST /card_style`: the person sets a card's kind or colour.
async fn card_style_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<CardStyleRequest>,
) -> Result<Json<CardChangeOutcome>, SettingsHttpError> {
    let person = board_person(&state)?;
    Ok(Json(
        crate::board_control::kanban_card_style(&state.work, &state.settings, req, person).await?,
    ))
}

/// `POST /card_reparent`: the person puts a card under another card, or
/// takes it out from under its parent.
async fn card_reparent_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<CardReparentRequest>,
) -> Result<Json<CardChangeOutcome>, SettingsHttpError> {
    let person = board_person(&state)?;
    Ok(Json(
        crate::board_control::kanban_card_reparent(&state.work, &state.settings, req, person)
            .await?,
    ))
}

/// `GET /card_history?card_id=…`: every stored version of a card.
async fn card_history_route(
    State(state): State<RouterState>,
    Query(q): Query<CardHistoryQuery>,
) -> Result<Json<Vec<KanbanCardVersion>>, SettingsHttpError> {
    Ok(Json(
        crate::board_control::kanban_card_history(&state.work, &q.card_id).await?,
    ))
}

/// `GET /card_history` query.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CardHistoryQuery {
    card_id: String,
}

/// `POST /board_column`: the person changes the board's columns.
async fn board_column_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<BoardColumnRequest>,
) -> Result<Json<Vec<KanbanColumn>>, SettingsHttpError> {
    let person = board_person(&state)?;
    let _guard = state.settings_write.lock().await;
    Ok(Json(
        crate::board_control::board_column_change(&state.work, &state.settings, req, person)
            .await?,
    ))
}

/// `POST /board_archived_lane`: the person shows or hides the Archived lane.
async fn board_archived_lane_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<ArchivedLaneRequest>,
) -> Result<Json<ArchivedLaneRequest>, SettingsHttpError> {
    let _guard = state.settings_write.lock().await;
    Ok(Json(
        crate::board_control::board_archived_lane_set(&state.settings, req).await?,
    ))
}

/// `POST /board_sub_cards`: the person shows sub-cards as their own cards, or
/// inside their parent.
async fn board_sub_cards_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<SubCardsRequest>,
) -> Result<Json<SubCardsRequest>, SettingsHttpError> {
    let _guard = state.settings_write.lock().await;
    Ok(Json(
        crate::board_control::board_sub_cards_set(&state.settings, req).await?,
    ))
}

/// `POST /board_session_remove`: the person takes a session off the board.
async fn board_session_remove_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<crate::dto::BoardSessionRemoveRequest>,
) -> Result<Json<crate::dto::BoardSessionRemoveRequest>, SettingsHttpError> {
    let sessions = state
        .board_sessions
        .clone()
        .ok_or_else(|| SettingsHttpError::NotHosted(NO_SESSIONS.to_owned()))?;
    let _guard = state.settings_write.lock().await;
    Ok(Json(
        crate::board_control::board_session_remove(&state.settings, &sessions, req).await?,
    ))
}

/// `POST /board_tag`: the person changes the board's colours, card kinds or
/// entry labels.
async fn board_tag_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<BoardTagRequest>,
) -> Result<StatusCode, SettingsHttpError> {
    let _guard = state.settings_write.lock().await;
    crate::board_control::board_tag_change(&state.settings, req).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /card_answer`: the developer's answer to a card's question, resuming the run waiting at
/// that card's gate when the card has one. Held open until the resumed run stops. A host that runs no workflows says so
/// with a 501 rather than accepting an answer nothing will act on.
async fn card_answer_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<CardAnswerRequest>,
) -> Response {
    if let Err(refusal) = crate::attachment_save::files_inside_open_folders(
        |real| state.open_folders.contains(real),
        &req.sent_paths(),
    ) {
        return outside_open_folders(refusal);
    }
    let runner = match &state.card_answer {
        CardAnswerHost::Hosted(runner) => runner,
        CardAnswerHost::NotHosted(why) => {
            return SettingsHttpError::NotHosted(why.to_string()).into_response();
        }
    };
    match runner.answer_request(req).await {
        Ok(outcome) => Json(outcome).into_response(),
        Err(e) => SettingsHttpError::from(e).into_response(),
    }
}

/// The 403 saying `path` is outside the folders open on this host; `None`
/// when it is inside one.
fn outside_open_folder(state: &RouterState, path: &str) -> Option<Response> {
    crate::attachment_save::inside_open_folders(
        |real| state.open_folders.contains(real),
        path,
        crate::attachment_save::OpenFolderUse::Folder,
    )
    .err()
    .map(outside_open_folders)
}

/// A place outside the folders open on this host: refused before anything is
/// read or written, in the words every host uses.
fn outside_open_folders(refusal: Box<crate::attachment_save::AttachmentSaveRefusal>) -> Response {
    (StatusCode::FORBIDDEN, Json(refusal)).into_response()
}

/// `GET /attachment_place?dir=`: where a new attachment made while working in
/// `dir` is saved, or that the person must choose a folder first.
async fn attachment_place_route(
    State(state): State<RouterState>,
    Query(q): Query<PlaceQuery>,
) -> Response {
    if let Some(refused) = outside_open_folder(&state, &q.dir) {
        return refused;
    }
    match crate::attachment_save::attachment_place(
        &state.work,
        &state.settings,
        std::path::Path::new(&q.dir),
    )
    .await
    {
        Ok(place) => Json(place).into_response(),
        Err(e) => save_refused(&e),
    }
}

#[derive(Deserialize)]
struct PlaceQuery {
    dir: String,
}

/// `{ "project", "folder" }` for `POST /attachment_place_choose`; a `null`
/// folder removes the project's choice.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlaceChoice {
    project: String,
    folder: Option<String>,
}

/// `POST /attachment_place_choose`: records where one project saves new
/// attachments and answers the new place.
async fn attachment_place_choose_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<PlaceChoice>,
) -> Response {
    for place in std::iter::once(&req.project).chain(req.folder.as_ref()) {
        if let Some(refused) = outside_open_folder(&state, place) {
            return refused;
        }
    }
    let _write = state.settings_write.lock().await;
    match crate::attachment_save::attachment_place_choose(
        &state.work,
        &state.settings,
        &req.project,
        req.folder.as_deref(),
    )
    .await
    {
        Ok(place) => Json(place).into_response(),
        Err(e) => save_refused(&e),
    }
}

/// `GET /open_project`: the project the desktop has open, `null` when none.
async fn open_project_route(State(state): State<RouterState>) -> Response {
    match crate::attachment_save::open_project(&state.work, &state.settings).await {
        Ok(open) => Json(open).into_response(),
        Err(e) => save_refused(&e),
    }
}

/// `{ "dir", "chosen"? }` for `POST /open_project`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenProjectRequest {
    dir: String,
    /// The person chose `dir` in the project picker; absent is false.
    #[serde(default)]
    chosen: bool,
}

/// `POST /open_project`: opens the project `dir` is in and answers it; a
/// folder in no project Hylla saves files in is refused, and so is one
/// outside a git repository the person did not choose.
async fn open_project_set_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<OpenProjectRequest>,
) -> Response {
    if let Some(refused) = outside_open_folder(&state, &req.dir) {
        return refused;
    }
    let _write = state.settings_write.lock().await;
    match crate::attachment_save::open_project_set(
        &state.work,
        &state.settings,
        std::path::Path::new(&req.dir),
        req.chosen,
    )
    .await
    {
        Ok((open, _)) => Json(open).into_response(),
        Err(e) => save_refused(&e),
    }
}

/// `POST /attachment_save?part=<json>` with the part's bytes as the body:
/// one part of a new file, the whole file when it is one part. The body is
/// read only up to the declared size limit.
async fn attachment_save_route(
    State(state): State<RouterState>,
    Query(q): Query<SaveQuery>,
    body: axum::body::Body,
) -> Response {
    let part: crate::attachment_save::UploadPart = match serde_json::from_str(&q.part) {
        Ok(part) => part,
        Err(e) => {
            return SettingsHttpError::Bad(format!("`part` is not an upload part: {e}"))
                .into_response();
        }
    };
    if let Some(refused) = outside_open_folder(&state, &part.dir) {
        return refused;
    }
    let limit = match state.settings.attachment_limits().await {
        Ok(Some(limits)) => usize::try_from(limits.max_bytes.get()).unwrap_or(usize::MAX),
        Ok(None) => {
            return save_refused(&crate::attachment_save::AttachmentSaveError::LimitsUndeclared);
        }
        Err(e) => return SettingsHttpError::Settings(e).into_response(),
    };
    let bytes = match axum::body::to_bytes(body, limit).await {
        Ok(bytes) => bytes,
        Err(e) => {
            return SettingsHttpError::Bad(format!("the part could not be read: {e}"))
                .into_response();
        }
    };
    match state
        .uploads
        .part(&state.work, &state.settings, part, &bytes)
        .await
    {
        Ok(step) => Json(step).into_response(),
        Err(e) => save_refused(&e),
    }
}

#[derive(Deserialize)]
struct SaveQuery {
    part: String,
}

/// `{ "card_id", "target_id"?, "paths" }` for `POST /card_attach`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CardAttachReq {
    card_id: String,
    #[serde(default)]
    target_id: Option<String>,
    paths: Vec<String>,
}

/// `POST /card_attach`: attaches files on this computer to a card, or to a
/// node on it, as the developer.
async fn card_attach_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<CardAttachReq>,
) -> Response {
    if let Err(refusal) = crate::attachment_save::files_inside_open_folders(
        |real| state.open_folders.contains(real),
        &req.paths,
    ) {
        return outside_open_folders(refusal);
    }
    let runner = match &state.card_answer {
        CardAnswerHost::Hosted(runner) => runner,
        CardAnswerHost::NotHosted(why) => {
            return SettingsHttpError::NotHosted(why.to_string()).into_response();
        }
    };
    // Each file attached is recorded as trusted in settings.db.
    let _write = state.settings_write.lock().await;
    match crate::attachment_save::card_attach(
        &state.work,
        &state.settings,
        runner.developer(),
        &req.card_id,
        req.target_id.as_deref(),
        req.paths,
    )
    .await
    {
        Ok(attached) => Json(attached).into_response(),
        Err(e) => save_refused(&e),
    }
}

/// `POST /card_create`: the person makes a board card with the files they
/// added.
async fn card_create_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<crate::dto::CardCreateRequest>,
) -> Response {
    if let Err(refusal) = crate::attachment_save::files_inside_open_folders(
        |real| state.open_folders.contains(real),
        &req.sent_paths(),
    ) {
        return outside_open_folders(refusal);
    }
    let person = match board_person(&state) {
        Ok(person) => person,
        Err(e) => return e.into_response(),
    };
    // Each file attached is recorded as trusted in settings.db.
    let _write = state.settings_write.lock().await;
    match crate::card_write::card_create_with_locks(
        &state.work,
        &state.settings,
        state
            .board_sessions
            .as_deref()
            .map(std::path::PathBuf::as_path),
        &person,
        req,
    )
    .await
    {
        Ok(made) => Json(made).into_response(),
        Err(e) => write_refused(&e),
    }
}

/// `POST /card_comment`: the person comments on a card with the files they
/// added.
async fn card_comment_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<crate::dto::CardCommentRequest>,
) -> Response {
    if let Err(refusal) = crate::attachment_save::files_inside_open_folders(
        |real| state.open_folders.contains(real),
        &req.sent_paths(),
    ) {
        return outside_open_folders(refusal);
    }
    let person = match board_person(&state) {
        Ok(person) => person,
        Err(e) => return e.into_response(),
    };
    let _write = state.settings_write.lock().await;
    match crate::card_write::card_comment_with_locks(
        &state.work,
        &state.settings,
        state
            .board_sessions
            .as_deref()
            .map(std::path::PathBuf::as_path),
        &person,
        req,
    )
    .await
    {
        Ok(said) => Json(said).into_response(),
        Err(e) => write_refused(&e),
    }
}

/// `{ "attachment_id", "send" }` for `POST /markup_copy`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MarkupCopyBody {
    attachment_id: String,
    /// The key the copy's comment is written under.
    send: String,
}

/// `POST /markup_copy`: saves a copy of a card's file beside it, for another
/// app to mark up.
async fn markup_copy_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<MarkupCopyBody>,
) -> Response {
    match crate::markup::markup_copy(&state.work, &state.settings, &req.attachment_id, &req.send)
        .await
    {
        Ok(saved) => Json(saved).into_response(),
        Err(e) => markup_refused(&e),
    }
}

/// `?path=` for `GET /markup_copy_now`.
#[derive(Debug, Deserialize)]
struct MarkupCopyNowQuery {
    path: String,
}

/// `GET /markup_copy_now?path=`: a marked copy as it is now, so Send can wait
/// for the person to have saved it.
async fn markup_copy_now_route(
    State(state): State<RouterState>,
    Query(q): Query<MarkupCopyNowQuery>,
) -> Response {
    if let Err(refusal) = crate::attachment_save::files_inside_open_folders(
        |real| state.open_folders.contains(real),
        std::slice::from_ref(&q.path),
    ) {
        return outside_open_folders(refusal);
    }
    match crate::markup::markup_copy_now(&state.work, &state.settings, &q.path).await {
        Ok(now) => Json(now).into_response(),
        Err(e) => markup_refused(&e),
    }
}

/// A refused markup copy: a 4xx carrying the person's words, a 500 for a
/// store fault.
fn markup_refused(e: &crate::markup::MarkupCopyError) -> Response {
    use crate::markup::MarkupCopyError as E;
    let status = match e {
        E::Save(inner) => return save_refused(inner),
        E::Original(crate::work_board::KanbanBoardError::AttachmentUntrusted(_)) => {
            StatusCode::FORBIDDEN
        }
        E::Original(crate::work_board::KanbanBoardError::Work(
            hylla_work::WorkError::UnknownAttachment { .. },
        )) => StatusCode::NOT_FOUND,
        E::Original(crate::work_board::KanbanBoardError::Work(
            hylla_work::WorkError::AttachmentGone { .. }
            | hylla_work::WorkError::AttachmentChanged { .. },
        ))
        | E::Copy(_) => StatusCode::CONFLICT,
        E::Original(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(crate::markup::markup_copy_refusal(e))).into_response()
}

/// A refused card or comment: a 4xx carrying the person's words, a 500 for a
/// store fault.
fn write_refused(e: &crate::card_write::CardWriteError) -> Response {
    use crate::card_write::CardWriteError as E;
    let status = match e {
        E::Attachment(inner) => return save_refused(inner),
        E::BlankText
        | E::UndeclaredColumn { .. }
        | E::Recipients(_)
        | E::Work(
            hylla_work::WorkError::EmptyTitle
            | hylla_work::WorkError::BadTitle { .. }
            | hylla_work::WorkError::InvalidKey { .. }
            | hylla_work::WorkError::PaddedName { .. },
        ) => StatusCode::BAD_REQUEST,
        E::Work(
            hylla_work::WorkError::CopyIsOriginal { .. }
            | hylla_work::WorkError::CopyOfNotEarlier { .. },
        ) => StatusCode::BAD_REQUEST,
        // A link the person made that cannot be made: theirs to fix.
        E::BadLink { .. }
        | E::Work(
            hylla_work::WorkError::Link(_)
            | hylla_work::WorkError::UnknownRef { .. }
            | hylla_work::WorkError::InvalidRef { .. },
        ) => StatusCode::BAD_REQUEST,
        E::NotACard { .. }
        | E::Work(
            hylla_work::WorkError::UnknownAttachment { .. }
            | hylla_work::WorkError::CopyOfElsewhere { .. },
        ) => StatusCode::NOT_FOUND,
        E::AlreadySaved { .. } | E::ColumnGoing { .. } => StatusCode::CONFLICT,
        E::Board(_) | E::Settings(_) | E::Work(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(crate::card_write::card_write_refusal(e))).into_response()
}

/// A refused save, attach or folder choice: a 4xx carrying the person's
/// words, a 500 for a store fault.
fn save_refused(e: &crate::attachment_save::AttachmentSaveError) -> Response {
    use crate::attachment_save::AttachmentSaveError as E;
    let status = match e {
        E::Settings(_) | E::Board(_) | E::Io { .. } | E::Left { .. } => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
        E::Work(
            hylla_work::WorkError::AttachmentPath { .. }
            | hylla_work::WorkError::AttachmentTooLarge { .. },
        ) => StatusCode::CONFLICT,
        E::Work(_) => StatusCode::INTERNAL_SERVER_ERROR,
        E::NotACard { .. } | E::TargetNotOnCard { .. } => StatusCode::NOT_FOUND,
        E::NotAFolder { .. } | E::NotAProject { .. } | E::BadName { .. } | E::Upload { .. } => {
            StatusCode::BAD_REQUEST
        }
        E::NoFolder { .. }
        | E::OutsideOwnFolder { .. }
        | E::DefaultUndeclared
        | E::LimitsUndeclared
        | E::UnsentKeepUndeclared
        | E::TooLarge { .. }
        | E::FolderRefused { .. }
        | E::NotAProjectFolder { .. }
        | E::NotWritable { .. }
        | E::NotInRepository { .. } => StatusCode::CONFLICT,
    };
    (
        status,
        Json(crate::attachment_save::attachment_save_refusal(e)),
    )
        .into_response()
}

/// `POST /workflow_run`: starts the DECLARED workflow the request names, under the capability it
/// presents, and reports where the run got to.
///
/// The request body is never logged and never echoed: it carries a live capability, which is why
/// [`WorkflowStartRequest`] derives neither `Debug` nor `Serialize`.
async fn workflow_run_route(
    State(state): State<RouterState>,
    WireJson(req): WireJson<WorkflowStartRequest>,
) -> Result<Json<WorkflowStartOutcome>, SettingsHttpError> {
    let starter = match &state.workflow_start {
        WorkflowStartHost::Hosted(starter) => starter,
        WorkflowStartHost::NotHosted(why) => {
            return Err(SettingsHttpError::NotHosted(why.to_string()));
        }
    };
    Ok(Json(starter.start(req).await?))
}

/// `POST /ingest`: runs a code-only ingest synchronously and returns its
/// terminal [`IngestSummary`] in the response body; the request holds open
/// until the batch has landed.
async fn ingest_start(
    State(state): State<RouterState>,
    Json(req): Json<IngestRequest>,
) -> Result<Json<IngestSummary>, FeError> {
    // Held for the whole ingest so a second ingest cannot open another
    // `BEGIN IMMEDIATE` on the shared corpus conn. The settings rows an ingest
    // records take `settings_write` inside the api, never for the ingest's length.
    let _write = state.corpus_write.lock().await;
    Ok(Json(state.api.ingest_start(req).await?))
}

/// `GET /ingest_choices`: every artifact type and prompt set an ingest may
/// declare, with the user's saved prompt set per type.
async fn ingest_choices(
    State(state): State<RouterState>,
) -> Result<Json<crate::dto::IngestChoices>, FeError> {
    Ok(Json(state.api.ingest_choices().await?))
}

/// `POST /ingest_type_default`: saves or clears the user's prompt set for one
/// type.
async fn ingest_type_default_set(
    State(state): State<RouterState>,
    Json(req): Json<crate::dto::IngestTypeDefaultRequest>,
) -> Result<StatusCode, FeError> {
    let _write = state.settings_write.lock().await;
    state.api.ingest_type_default_set(req).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Trust / harness / prompt HTTP shims: `hylla-settings`' typed CRUD over JSON,
// so a browser-context FE reaches the same doors the desktop IPC does.
// ---------------------------------------------------------------------------

/// Error surface for the settings shims. `SettingsError` and `IntoResponse` are
/// both foreign here, so the orphan rule forbids the direct impl — this LOCAL
/// type carries it. `Bad` = a malformed wire token → 400; `NotFound` = a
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
    /// A work-graph read failed on a row or store no request supplied → 500.
    Internal(String),
    /// This host serves no such capability, so no retry can succeed → 501.
    NotHosted(String),
    /// The presented authority does not cover the request → 403. Distinct from `NotFound`: an
    /// unauthorized caller must not learn from the status whether the target exists.
    Forbidden(String),
}

impl From<SettingsError> for SettingsHttpError {
    fn from(e: SettingsError) -> Self {
        SettingsHttpError::Settings(e)
    }
}

impl From<KanbanBoardError> for SettingsHttpError {
    fn from(e: KanbanBoardError) -> Self {
        match e {
            KanbanBoardError::Settings(e) => SettingsHttpError::Settings(e),
            KanbanBoardError::NotACard { .. }
            | KanbanBoardError::BadCursor { .. }
            | KanbanBoardError::BadSince { .. } => SettingsHttpError::Bad(e.to_string()),
            other @ (KanbanBoardError::Corrupt { .. }
            | KanbanBoardError::AttachmentLimitsUndeclared
            | KanbanBoardError::BoardSyncUndeclared
            | KanbanBoardError::AttachmentUntrusted(_)
            | KanbanBoardError::Work(_)
            | KanbanBoardError::Storage(_)
            | KanbanBoardError::Model(_)) => SettingsHttpError::Internal(other.to_string()),
        }
    }
}

impl From<CardDeleteError> for SettingsHttpError {
    fn from(e: CardDeleteError) -> Self {
        match e {
            CardDeleteError::UnknownCard { .. } => SettingsHttpError::NotFound(e.to_string()),
            CardDeleteError::NotABoardCard { .. } => SettingsHttpError::Bad(e.to_string()),
            CardDeleteError::StillReferenced { .. } | CardDeleteError::Drift { .. } => {
                SettingsHttpError::Conflict(e.to_string())
            }
            CardDeleteError::Work(_) => SettingsHttpError::Internal(e.to_string()),
        }
    }
}

impl From<CardChangeError> for SettingsHttpError {
    fn from(e: CardChangeError) -> Self {
        match e {
            CardChangeError::UnknownCard { .. } | CardChangeError::NoSuchSession { .. } => {
                SettingsHttpError::NotFound(e.to_string())
            }
            CardChangeError::NotABoardCard { .. }
            | CardChangeError::UndeclaredColumn { .. }
            | CardChangeError::ParentRefused { .. } => SettingsHttpError::Bad(e.to_string()),
            CardChangeError::Drift { .. }
            | CardChangeError::ColumnNotEmpty { .. }
            | CardChangeError::ColumnGoing { .. }
            | CardChangeError::SessionConnected { .. }
            | CardChangeError::SessionHeldByAgent { .. } => {
                SettingsHttpError::Conflict(e.to_string())
            }
            CardChangeError::Declaration(inner) => SettingsHttpError::Settings(inner),
            // A link the person made that cannot be made, in their words.
            CardChangeError::Link(inner) => {
                SettingsHttpError::Bad(crate::card_write::card_write_refusal(&inner).error)
            }
            CardChangeError::Recipients(inner) => {
                SettingsHttpError::Bad(crate::card_write::recipient_refusal(&inner).error)
            }
            CardChangeError::RecipientsWithText | CardChangeError::EditorsWithOther => {
                SettingsHttpError::Bad(e.to_string())
            }
            CardChangeError::Refused(_)
            | CardChangeError::NotApproved(_)
            | CardChangeError::NotAllowed(_) => SettingsHttpError::Bad(e.to_string()),
            CardChangeError::Board(inner) => inner.into(),
            CardChangeError::Work(_) | CardChangeError::SessionUnknown { .. } => {
                SettingsHttpError::Internal(e.to_string())
            }
        }
    }
}

impl From<CardAnswerError> for SettingsHttpError {
    fn from(e: CardAnswerError) -> Self {
        match e {
            CardAnswerError::EmptyAnswer
            | CardAnswerError::NeedsDecision
            | CardAnswerError::NotASettingsRequest
            | CardAnswerError::DecisionWithFiles
            | CardAnswerError::DecisionWithLinks
            | CardAnswerError::LinksOnRunCard => SettingsHttpError::Bad(e.to_string()),
            // A link the answer makes was refused; the answer was not written.
            CardAnswerError::Link(inner) => {
                SettingsHttpError::Bad(crate::card_write::card_write_refusal(&inner).error)
            }
            // The settings moved since the request was asked: the state refuses it.
            CardAnswerError::SettingsChanged { .. } => SettingsHttpError::Conflict(e.to_string()),
            // The declaration the request writes cannot be used here: the
            // same refusal the Settings window gives, before anything lands.
            CardAnswerError::NotReady { .. } => SettingsHttpError::Bad(e.to_string()),
            CardAnswerError::Decision(_) => SettingsHttpError::Internal(e.to_string()),
            // A question absent from the named card is, for that card, a question that does not
            // exist.
            CardAnswerError::UnknownCard { .. }
            | CardAnswerError::UnknownQuestion { .. }
            | CardAnswerError::QuestionNotOnCard { .. } => {
                SettingsHttpError::NotFound(e.to_string())
            }
            CardAnswerError::AlreadyAnswered { .. }
            | CardAnswerError::GateNotWaiting { .. }
            | CardAnswerError::GateExpired { .. } => SettingsHttpError::Conflict(e.to_string()),
            // A file the answer carries was refused; the answer was not written.
            CardAnswerError::Attachment(inner) => SettingsHttpError::Conflict(
                crate::attachment_save::attachment_save_refusal(&inner).error,
            ),
            // The person picked who gets it; the answer was not written.
            CardAnswerError::Recipients(inner) => {
                SettingsHttpError::Bad(crate::card_write::recipient_refusal(&inner).error)
            }
            // Settings here is only the gate read, so none of its 4xx variants is the caller's.
            CardAnswerError::Settings(_)
            | CardAnswerError::Board(_)
            | CardAnswerError::Work(_)
            | CardAnswerError::Config(_)
            | CardAnswerError::Resume(_) => SettingsHttpError::Internal(e.to_string()),
        }
    }
}

impl From<WorkflowStartError> for SettingsHttpError {
    fn from(e: WorkflowStartError) -> Self {
        match &e {
            WorkflowStartError::BlankField { .. } => SettingsHttpError::Bad(e.to_string()),
            WorkflowStartError::Config(_) => SettingsHttpError::Internal(e.to_string()),
            WorkflowStartError::Run(inner) => match **inner {
                // Admission runs before the definition is read, so a refused caller learns
                // nothing about what is declared; keeping this off 404 preserves that.
                DeclaredRunError::Admission(_) | DeclaredRunError::RunNotAdmitted { .. } => {
                    SettingsHttpError::Forbidden(e.to_string())
                }
                DeclaredRunError::UnknownDefinition { .. } => {
                    SettingsHttpError::NotFound(e.to_string())
                }
                // The same declaration refuses with the same status on the run path as on
                // `GET /workflow_def`: one classification, never two that drift.
                DeclaredRunError::Definition(ref def) if is_author_error(def) => {
                    SettingsHttpError::Bad(e.to_string())
                }
                DeclaredRunError::Definition(_)
                | DeclaredRunError::Config(_)
                | DeclaredRunError::BoundOverflow { .. }
                | DeclaredRunError::Work(_)
                | DeclaredRunError::Runtime(_)
                | DeclaredRunError::Unaudited { .. }
                | DeclaredRunError::FailedUnaudited { .. }
                | DeclaredRunError::Unprojected(_) => SettingsHttpError::Internal(e.to_string()),
            },
        }
    }
}

impl IntoResponse for SettingsHttpError {
    fn into_response(self) -> Response {
        // Branch on the typed variant (never string-match): the fail-loud
        // input rejections map to 4xx; a prompt miss is 404; corruption /
        // backend / schema failures are 500; an exhausted contention budget is
        // 503, the one class that tells the client to retry.
        let changed_elsewhere = matches!(
            self,
            SettingsHttpError::Settings(SettingsError::ConceptAnalogyPolicyChanged { .. })
        );
        let (status, msg) = match self {
            SettingsHttpError::Bad(m) => (StatusCode::BAD_REQUEST, m),
            SettingsHttpError::NotFound(m) => (StatusCode::NOT_FOUND, m),
            SettingsHttpError::Conflict(m) => (StatusCode::CONFLICT, m),
            SettingsHttpError::Internal(m) => (StatusCode::INTERNAL_SERVER_ERROR, m),
            SettingsHttpError::NotHosted(m) => (StatusCode::NOT_IMPLEMENTED, m),
            SettingsHttpError::Forbidden(m) => (StatusCode::FORBIDDEN, m),
            SettingsHttpError::Settings(e) => {
                let status = match &e {
                    SettingsError::Admission(source) => match source {
                        hylla_settings::AdmissionError::Busy => StatusCode::SERVICE_UNAVAILABLE,
                        hylla_settings::AdmissionError::WrongRoot
                        | hylla_settings::AdmissionError::Io(_)
                        | hylla_settings::AdmissionError::Join(_) => {
                            StatusCode::INTERNAL_SERVER_ERROR
                        }
                    },
                    SettingsError::RelativeTrustPath { .. }
                    // Same class as the sibling above: a caller-supplied path
                    // that cannot anchor anything. The variant carries only the
                    // path the caller itself sent.
                    | SettingsError::RelativeArtifactRoot { .. }
                    | SettingsError::UnknownTrustDecision { .. }
                    | SettingsError::TrustPathTooBroad { .. }
                    // An attachments folder the caller named that is not an
                    // absolute path, or a default that leaves the repository.
                    | SettingsError::InvalidAttachmentFolder { .. }
                    // A default-recipients list the caller declared that would
                    // reach no one, or names no one a reader can tell apart.
                    | SettingsError::InvalidBoardRecipients { .. }
                    // An alias or session name that would mean two sessions.
                    | SettingsError::InvalidBoardNames { .. }
                    // A recipient-picker window of no days.
                    | SettingsError::InvalidBoardSessions { .. }
                    // A queue declaration it could not act on.
                    | SettingsError::InvalidBoardQueue { .. }
                    // A thresholds row with a missing field, a blank model or
                    // a score outside 0 to 1.
                    | SettingsError::InvalidConceptAnalogyPolicy { .. }
                    | SettingsError::InvalidTimeout { .. }
                    // Client sent a profile carrying resolved env VALUES, which
                    // Hylla refuses to persist by design (the secrets rule) → bad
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
                    | SettingsError::InvalidRouteEnvName { .. }
                    // The same refusal for a profile's passed variable NAMES.
                    | SettingsError::InvalidProfileEnvName { .. }
                    // A blank or whitespace effort: the caller's level to fix.
                    | SettingsError::InvalidRouteEffort { .. }
                    // The caller declared a node type with a blank half, which
                    // only the caller can correct. The variant carries the raw
                    // kind the caller itself sent and a `&'static str` naming
                    // which half, so `e.to_string()` echoes nothing else.
                    | SettingsError::BlankNodeTypeDeclaration { .. }
                    // The caller sent a body that instructs nothing, or one
                    // whose fence does not enclose its content slot — both the
                    // caller's to correct. Each variant carries the key the
                    // caller itself sent and never the rejected body.
                    | SettingsError::BlankPromptTemplate { .. }
                    | SettingsError::UnservablePromptTemplate { .. }
                    // A body that would give a profile two bodies for one kind:
                    // the caller's write, fixed by deleting a body or leaving a
                    // component out. Names only components and profiles.
                    | SettingsError::PromptBodyOverlap { .. }
                    // A lagom ceiling or deny set the caller declared breaks the
                    // write rule, or a route the caller declared names one that
                    // does not exist: both the caller's to fix. The variants
                    // name the variable of a refused env entry, never its value.
                    | SettingsError::InvalidLagomAsset { .. }
                    | SettingsError::UnknownLagomAsset { .. }
                    // A route the caller declared names a harness profile that
                    // does not exist: the same class. It names only the profile.
                    | SettingsError::UnknownRouteProfile { .. }
                    // A route that names no profile, or declares a turn limit
                    // no route accepts yet: the caller's to fix.
                    | SettingsError::RouteNeedsProfile { .. }
                    | SettingsError::RouteMaxTurnsNotAccepted { .. }
                    // An agent type name that is blank or padded, a model
                    // that is no plain word, or an update that left out a
                    // field: the caller's to fix. None shows the value.
                    | SettingsError::InvalidAgentTypeName { .. }
                    | SettingsError::InvalidAgentTypeModel { .. }
                    | SettingsError::AgentTypeFieldRequired { .. }
                    // An agent type that names a start profile that does not
                    // exist: the caller's to fix. It names only the profile.
                    | SettingsError::UnknownStartProfile { .. }
                    // A fresh-or-kept spelling that is none of its field's
                    // values: the caller's to fix. It names only the field.
                    | SettingsError::InvalidFreshOrKept { .. }
                    // A naming rule that does not parse: the caller's to fix.
                    // It names the field and at most the slot it used.
                    | SettingsError::InvalidNamingRule { .. }
                    // A declared run name that is blank or padded, or an argv
                    // with nothing to run: the caller's to fix.
                    | SettingsError::InvalidDeclaredRunName { .. }
                    | SettingsError::InvalidDeclaredRunArgv { .. }
                    // An agent record field that is empty, relative, or names
                    // no stored type: the caller's to fix. It names the field.
                    | SettingsError::InvalidAgentRecord { .. }
                    // A board search setting no search could honour, such as
                    // embeddings on with no model named: the caller's to fix.
                    | SettingsError::InvalidBoardSearch { .. }
                    // A board column, colour, kind or label the caller named
                    // badly, or one the board does not declare: the refusal
                    // lists what it does declare, and the caller picks again.
                    | SettingsError::InvalidBoardDeclaration { .. }
                    | SettingsError::UnknownBoardDeclaration { .. } => StatusCode::BAD_REQUEST,
                    SettingsError::PromptNotFound { .. }
                    // A body written into a component nobody created: the
                    // component the request names is absent.
                    | SettingsError::UnknownPromptGroup { .. }
                    | SettingsError::LspNotRegistered { .. }
                    | SettingsError::AgentTypeNotFound { .. }
                    | SettingsError::DeclaredRunNotFound { .. }
                    | SettingsError::AgentRecordNotFound { .. }
                    | SettingsError::NotShipped { .. } => StatusCode::NOT_FOUND,
                    // This group's criterion: a well-formed request the CURRENT
                    // resource state refuses — distinct from a malformed 400 or
                    // an absent-row 404. RFC 9110 15.5.10 says a conflict MIGHT
                    // be resolvable, and the members differ in whether it is.
                    //
                    // Refcounted trust-reserve CAS races: a rival artifact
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
                    | SettingsError::ProfileInUse { .. }
                    // The same shape for a custom lagom ceiling or deny set a
                    // route still names.
                    | SettingsError::LagomAssetInUse { .. }
                    // A board column a workflow event still moves steps to, or a
                    // colour still in use: cleared by changing those first.
                    | SettingsError::BoardDeclarationInUse { .. }
                    // Another agent type holds the name: cleared by choosing
                    // another or renaming that one first.
                    | SettingsError::AgentTypeNameTaken { .. }
                    // A reset of a shipped agent type the user renamed:
                    // cleared by renaming it back or removing it first.
                    | SettingsError::AgentTypeRenamed { .. }
                    // A reset of a shipped start row the stored rows refuse:
                    // the user's own row, a missing component, or a profile the
                    // shipped body would break. Cleared by changing those first.
                    | SettingsError::StartRowRefused(_)
                    // Another declared run holds the name: the same remedy.
                    | SettingsError::DeclaredRunNameTaken { .. }
                    // A short id given before, or a name or terminal another
                    // agent holds: cleared by choosing another.
                    | SettingsError::AgentRecordTaken { .. }
                    // An alias change touching a name a serve or an agent holds,
                    // or one whose holder could not be read: cleared once that
                    // holder ends.
                    | SettingsError::BoardNameHeld { .. }
                    | SettingsError::BoardNameOwnershipUnknown { .. }
                    // An agent in another state than the write expects: the
                    // state refuses it.
                    | SettingsError::AgentStateRefused { .. }
                    // A write built on a read of a row another writer has
                    // since changed: cleared by reading it again.
                    | SettingsError::ConceptAnalogyPolicyChanged { .. }
                    // A settings request whose settings changed since it was
                    // asked, or that was already decided: the state refuses it.
                    | SettingsError::ChangeStale { .. }
                    | SettingsError::RequestDecided { .. } => StatusCode::CONFLICT,
                    // A request naming what settings.db lacks: no write the
                    // person can make applies it.
                    SettingsError::ChangeSetRefused(_) => StatusCode::UNPROCESSABLE_ENTITY,
                    SettingsError::UnsupportedSchemaVersion { .. }
                    | SettingsError::CorruptRow(_)
                    // A stored row no request wrote: the operator declares it
                    // again; the request reading it cannot correct it.
                    | SettingsError::UnreadableBoardSearch { .. }
                    // A stored agent record whose state word this build does
                    // not know: no request wrote it.
                    | SettingsError::UnknownAgentState { .. }
                    // A row this host needs is absent: the operator restores
                    // it; no request supplied or can supply it.
                    | SettingsError::Undeclared { .. }
                    // A stored row that does not read back as its declaration:
                    // the operator repairs or resets the row.
                    | SettingsError::UnreadableDeclaration { .. }
                    | SettingsError::Backend(_)
                    | SettingsError::Json(_)
                    // Storage could not guarantee secure deletion — a backend
                    // condition the caller's request cannot cause or correct.
                    | SettingsError::SecureDeleteUnavailable { .. }
                    // Storage could not enforce referential integrity — same
                    // class: a backend condition no request can cause or fix.
                    | SettingsError::ForeignKeysUnavailable { .. }
                    // Storage could not keep reads apart from writes — same
                    // class again.
                    | SettingsError::WriteAheadLogUnavailable { .. }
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
                    | SettingsError::LockRetryExhausted { .. }
                    | SettingsError::OpenLockContended { .. }
                    // The board's names stayed busy for the whole bounded wait.
                    | SettingsError::BoardNamesBusy { .. } => {
                        StatusCode::SERVICE_UNAVAILABLE
                    }
                };
                (status, e.to_string())
            }
        };
        // A client branches on the field, never on the words.
        let body = if changed_elsewhere {
            serde_json::json!({ "error": msg, "changed_elsewhere": true })
        } else {
            serde_json::json!({ "error": msg })
        };
        let mut response = (status, Json(body)).into_response();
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
/// so the FE asserts one error shape.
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
        "none" => Ok(ApiAuthMode::None),
        other => Err(SettingsHttpError::Bad(format!(
            "unknown api_auth_mode {other:?} (want \"subscription\", \"api_key\" or \"none\")"
        ))),
    }
}

/// [`ApiAuthMode`] → wire token.
fn auth_mode_str(m: ApiAuthMode) -> &'static str {
    match m {
        ApiAuthMode::Subscription => "subscription",
        ApiAuthMode::ApiKey => "api_key",
        ApiAuthMode::None => "none",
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
/// reported `unknown`, never coerced (trust-gate invariant).
async fn trust_check(
    State(state): State<RouterState>,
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
    State(state): State<RouterState>,
    WireJson(req): WireJson<TrustSetReq>,
) -> Result<Json<TrustDecisionResp>, SettingsHttpError> {
    let kind = parse_trust_kind(&req.kind)?;
    let decision = parse_trust_decision(&req.decision)?;
    // Serialize settings.db writers (parse/validate 400s stay lock-free).
    let _write = state.settings_write.lock().await;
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
    State(state): State<RouterState>,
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

/// `POST /trust_revoke { path }`: removes the decision stored for exactly
/// `path`, the owner's undo. Answers `true` when one existed — the Tauri leg's
/// shape.
async fn trust_revoke(
    State(state): State<RouterState>,
    WireJson(req): WireJson<TrustCheckReq>,
) -> Result<Json<bool>, SettingsHttpError> {
    let _write = state.settings_write.lock().await;
    let removed = state.settings.trust_revoke(req.path.as_str()).await?;
    Ok(Json(removed))
}

/// One pending `GET /trust_requests` row — the Tauri leg's shape.
#[derive(Serialize)]
struct TrustRequestRow {
    path: String,
    kind: String,
}

/// `GET /trust_requests`: the paths a GDD leg refused that no decision covers
/// yet — what the app asks the owner about. Fully drained.
async fn trust_requests_pending(
    State(state): State<RouterState>,
) -> Result<Json<Vec<TrustRequestRow>>, SettingsHttpError> {
    let rows = state
        .settings
        .trust_requests_pending()
        .await?
        .into_iter()
        .map(|r| TrustRequestRow {
            path: r.path.into_string(),
            kind: trust_kind_str(r.kind).into(),
        })
        .collect();
    Ok(Json(rows))
}

/// `{ "path", "kind": "dir|repo" }` for `POST /trust_requests`.
#[derive(Deserialize)]
struct TrustRequestReq {
    path: String,
    kind: String,
}

/// `POST /trust_requests`: records a pending request, as a refusing GDD leg
/// does. It grants nothing; only `/trust_set` decides.
async fn trust_request_record(
    State(state): State<RouterState>,
    WireJson(req): WireJson<TrustRequestReq>,
) -> Result<StatusCode, SettingsHttpError> {
    let kind = parse_trust_kind(&req.kind)?;
    let _write = state.settings_write.lock().await;
    state
        .settings
        .trust_request_record(req.path.as_str(), kind)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /trust_requests?path=<p>`: the owner answered, so the request is
/// dropped. Answers `true` when one was pending — the Tauri leg's shape.
async fn trust_request_clear(
    State(state): State<RouterState>,
    Query(req): Query<TrustCheckReq>,
) -> Result<Json<bool>, SettingsHttpError> {
    let _write = state.settings_write.lock().await;
    let cleared = state
        .settings
        .trust_request_clear(req.path.as_str())
        .await?;
    Ok(Json(cleared))
}

/// The full harness tuple on the wire (schema v11). Enum fields
/// are lowercase string tokens; `updated_at` (Unix seconds) is OUTPUT-only —
/// `harness_upsert` restamps it, so an inbound value is ignored.
///
/// `argv` crosses the wire as a JSON ARRAY and is NEVER joined/split — a
/// string round-trip would shell-split any element containing a space, which
/// `hylla-harness/src/profile.rs` forbids.
#[derive(Serialize, Deserialize)]
struct HarnessWire {
    name: String,
    #[serde(default)]
    argv: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    /// Variable NAMES the spawn passes from its environment. Required: the
    /// write replaces the row, so an omitted field would silently clear the
    /// pass-through and break the next spawn far from the edit.
    env_names: Vec<String>,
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
            env_names: p.env_names,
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
    /// captured `donor` (its type is un-nameable here; `harness_upsert`
    /// overwrites it anyway). Unknown enum tokens fail loud as 400.
    fn into_profile(self, donor: &HarnessProfile) -> Result<HarnessProfile, SettingsHttpError> {
        Ok(HarnessProfile {
            name: self.name,
            argv: self.argv,
            env: self.env,
            env_names: self.env_names,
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
    State(state): State<RouterState>,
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
    State(state): State<RouterState>,
    WireJson(wire): WireJson<HarnessWire>,
) -> Result<StatusCode, SettingsHttpError> {
    let profile = wire.into_profile(&state.harness_ts_donor)?;
    // Serialize settings.db writers (wire-parse 400s stay lock-free).
    let _write = state.settings_write.lock().await;
    state.settings.harness_upsert(&profile).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `?name=<n>` for `DELETE /harness`. Key is the v11 profile identity `name`;
/// the pre-v11 `prefix` key is a CLEAN BREAK, no alias.
#[derive(Deserialize)]
struct NameParam {
    name: String,
}

/// `DELETE /harness?name=<n>`: 204 if removed, 404 if the name was absent, 409
/// if an `agent_routes` row still names it.
async fn harness_delete(
    State(state): State<RouterState>,
    Query(q): Query<NameParam>,
) -> Result<StatusCode, SettingsHttpError> {
    let _write = state.settings_write.lock().await;
    if state.settings.harness_delete(&q.name).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(SettingsHttpError::NotFound(format!(
            "no harness profile for name {:?}",
            q.name
        )))
    }
}

/// A seeding failure behind a review or reset: a settings refusal keeps its own status, and a
/// malformed shipped asset is a build defect the caller cannot correct.
impl From<hylla_workflow::SeedError> for SettingsHttpError {
    fn from(e: hylla_workflow::SeedError) -> Self {
        match e {
            hylla_workflow::SeedError::Settings(e) => SettingsHttpError::Settings(e),
            other => SettingsHttpError::Internal(other.to_string()),
        }
    }
}

/// A refused reset: a settings refusal keeps its own status, [`SettingsError::NotShipped`] a 404.
impl From<hylla_workflow::ResetError> for SettingsHttpError {
    fn from(e: hylla_workflow::ResetError) -> Self {
        match e {
            hylla_workflow::ResetError::Settings(e) => SettingsHttpError::Settings(e),
            hylla_workflow::ResetError::Shipped(e) => e.into(),
        }
    }
}

/// `GET /shipped_differences`: every seeded row holding something other than what this
/// release ships, with both sides.
async fn shipped_differences(
    State(state): State<RouterState>,
) -> Result<Json<Vec<hylla_settings::ShippedDifference>>, SettingsHttpError> {
    Ok(Json(
        hylla_workflow::shipped_differences(&state.settings).await?,
    ))
}

/// Body of `POST /shipped_reset`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShippedResetBody {
    id: String,
}

/// `POST /shipped_reset {"id": "<set>/<key>"}`: 204 once the row holds the shipped default,
/// 404 when nothing ships under `id`.
async fn shipped_reset(
    State(state): State<RouterState>,
    WireJson(body): WireJson<ShippedResetBody>,
) -> Result<StatusCode, SettingsHttpError> {
    let _write = state.settings_write.lock().await;
    hylla_workflow::reset_to_shipped(&state.settings, &body.id).await?;
    Ok(StatusCode::NO_CONTENT)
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
    State(state): State<RouterState>,
    Query(q): Query<RouteKeyParam>,
) -> Result<StatusCode, SettingsHttpError> {
    let _write = state.settings_write.lock().await;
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
/// Every keyed route REQUIRES the group: no component is picked for a caller
/// who named none. An unusable name is a loud 400: coercing it to another
/// group would silently serve that group's bodies.
fn wire_group(raw: &str) -> Result<ProfileName, SettingsHttpError> {
    ProfileName::parse(raw).map_err(|e| SettingsHttpError::Bad(e.to_string()))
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
    State(state): State<RouterState>,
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
    prompt_group: String,
    node_type: String,
    action: String,
}

/// `GET /prompt_template?prompt_group=&node_type=&action=`: ONE template.
///
/// Distinct from the `/prompt` list because a miss must be ANSWERABLE. An empty
/// list is a successful response, so a list surface cannot tell a client that
/// the group it named holds no such template; only a single-row read can carry
/// the fail-loud [`SettingsError::PromptNotFound`] (404, naming the group). The
/// registry has no generic fallback, so serving another group's body here would
/// hide exactly the misconfiguration the caller needs to see.
async fn prompt_get(
    State(state): State<RouterState>,
    Query(q): Query<PromptGetParams>,
) -> Result<Json<PromptRow>, SettingsHttpError> {
    let group = wire_group(&q.prompt_group)?;
    let found = state
        .settings
        .prompt_get(&group, &q.node_type, &q.action)
        .await?;
    Ok(Json(PromptRow::from(found)))
}

/// `{ "prompt_group", "node_type", "action", "template" }` for `POST /prompt`.
#[derive(Deserialize)]
struct PromptUpsertReq {
    prompt_group: String,
    node_type: String,
    action: String,
    template: String,
}

/// `POST /prompt`: upserts a `(prompt_group, node_type, action)` template,
/// judged against the shipped prompt layer ingest resolves beneath the rows.
async fn prompt_upsert(
    State(state): State<RouterState>,
    WireJson(req): WireJson<PromptUpsertReq>,
) -> Result<StatusCode, SettingsHttpError> {
    let group = wire_group(&req.prompt_group)?;
    let shipped = hylla_workflow::shipped_prompt_components()?;
    let _write = state.settings_write.lock().await;
    state
        .settings
        .prompt_upsert(shipped, &group, &req.node_type, &req.action, &req.template)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `?prompt_group=&node_type=&action=` for `DELETE /prompt`.
#[derive(Deserialize)]
struct PromptKeyParam {
    prompt_group: String,
    node_type: String,
    action: String,
}

/// `DELETE /prompt?prompt_group=&node_type=&action=`: 204 if removed, 404 if
/// absent. Scoped to the group, so a delete can never reach a sibling's body.
async fn prompt_delete(
    State(state): State<RouterState>,
    Query(q): Query<PromptKeyParam>,
) -> Result<StatusCode, SettingsHttpError> {
    let group = wire_group(&q.prompt_group)?;
    let _write = state.settings_write.lock().await;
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

/// `{ "name", "description" }` for `POST /prompt_group`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PromptGroupCreateReq {
    name: String,
    description: String,
}

/// `POST /prompt_group`: creates one described prompt component — the same
/// write the desktop's `hylla_group_create` makes. 204 once created; 400 for an
/// unusable name or a blank description; 409 when the name is taken — by a row
/// or by a shipped component standing beneath the rows — which is refused
/// rather than merged.
async fn prompt_group_create(
    State(state): State<RouterState>,
    WireJson(req): WireJson<PromptGroupCreateReq>,
) -> Result<StatusCode, SettingsHttpError> {
    let name = wire_group(&req.name)?;
    let description = hylla_settings::Description::parse(&req.description)
        .map_err(|e| SettingsHttpError::Bad(e.to_string()))?;
    let shipped = hylla_workflow::shipped_prompt_components()?;
    let _write = state.settings_write.lock().await;
    match state
        .settings
        .group_create_described(shipped, &name, &description)
        .await
    {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(e @ hylla_settings::GroupCreateError::AlreadyExists { .. }) => {
            Err(SettingsHttpError::Conflict(e.to_string()))
        }
        Err(hylla_settings::GroupCreateError::Settings(e)) => Err(e.into()),
    }
}

// ---------------------------------------------------------------------------
// Per-node-type summarization granularity.
//
// The FULL `(prompt_group, node_type)` key travels in both directions: the
// group axis exists so two groups can summarize the same node type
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
    prompt_group: String,
    node_type: String,
}

/// `GET /granularity?prompt_group=&node_type=`: the granularity declared for
/// ONE `(group, node type)`, or a 404 when the user declared none.
async fn granularity_get(
    State(state): State<RouterState>,
    Query(q): Query<GranularityGetParams>,
) -> Result<Json<GranularityRow>, SettingsHttpError> {
    let group = wire_group(&q.prompt_group)?;
    let found = state.settings.granularity_get(&group, &q.node_type).await?;
    Ok(Json(GranularityRow::from(found)))
}

/// `{ "prompt_group", "node_type", "granularity" }` for `POST /granularity`.
#[derive(Deserialize)]
struct GranularitySetReq {
    prompt_group: String,
    node_type: String,
    granularity: String,
}

/// `POST /granularity`: declares the granularity for `(group, node type)`.
///
/// `granularity` is forwarded verbatim — no trim, no fold. A value this shim
/// rewrote is a value Hylla decided.
async fn granularity_set(
    State(state): State<RouterState>,
    WireJson(req): WireJson<GranularitySetReq>,
) -> Result<StatusCode, SettingsHttpError> {
    let group = wire_group(&req.prompt_group)?;
    let _write = state.settings_write.lock().await;
    state
        .settings
        .granularity_set(&group, &req.node_type, &req.granularity)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Per-algo model settings, mirroring the Tauri `hylla_model_settings_*`
// commands so a browser FE hits the same vocabulary. Model settings live in the
// flat `settings` KV under the SHARED canonical `models.<algo_id>` key
// ([`hylla_settings::model_setting_key`] — one key across MCP/Tauri/HTTP);
// `AlgoModelSetting::validate` gates every upsert BEFORE the write (invalid =
// loud 400, nothing persisted).
// ---------------------------------------------------------------------------

/// One per-algo model setting on the wire: routing `algo_id` + its validated
/// [`AlgoModelSetting`] payload; `updated_at` (Unix seconds) is OUTPUT-only.
/// Byte-identical field shape to the Tauri `ModelSettingWire`.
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
/// model-setting rows, strips the prefix back to `algo_id`, deserializes each
/// value. A row that fails to deserialize is a LOUD corrupt-row 500 (names the
/// key) — never silently skipped. Factored out of the handler so the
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
/// atomically when `create_only` is true or upserts otherwise.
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
    State(state): State<RouterState>,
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
    State(state): State<RouterState>,
    Query(params): Query<ModelSettingWriteParams>,
    WireJson(wire): WireJson<ModelSettingWire>,
) -> Result<StatusCode, SettingsHttpError> {
    // Validate BEFORE taking the write-lock so a malformed payload 400s without
    // contending the lock (fail-loud, nothing lands).
    wire.setting
        .validate(&wire.algo_id)
        .map_err(|e| SettingsHttpError::Bad(e.to_string()))?;
    let _write = state.settings_write.lock().await;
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
    State(state): State<RouterState>,
    Query(q): Query<AlgoIdParam>,
) -> Result<StatusCode, SettingsHttpError> {
    let _write = state.settings_write.lock().await;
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
// Provider endpoints, mirroring the Tauri `hylla_provider_settings_*` commands.
// The rows and their rules live in `hylla_settings` (`SettingsDb::provider_*`);
// these handlers hold only the wire shape and its statuses. The core runs
// `ProviderSetting::validate` BEFORE every write.
//
// SECRETS: the wire carries `key_env_var`, a variable NAME. `validate` runs it
// through `EnvVarName::parse`, so a pasted VALUE is a 400 with nothing
// persisted, and `deny_unknown_fields` refuses any field a caller invents to
// carry one.
// ---------------------------------------------------------------------------

/// One provider endpoint on the wire: routing `provider_id` + its validated
/// [`ProviderSetting`]; `updated_at` (Unix seconds) and `fault` are
/// OUTPUT-only. `fault` is the core's screen of a stored row, passed through.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProviderSettingWire {
    provider_id: String,
    setting: ProviderSetting,
    #[serde(default)]
    updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fault: Option<ProviderRowFault>,
}

/// This door's status and words for a core provider-setting failure: a bad
/// setting is a 400, a create-only clash a 409, a corrupt row a 500 naming
/// the key.
fn provider_setting_http_error(e: ProviderSettingError) -> SettingsHttpError {
    match e {
        ProviderSettingError::Invalid(e) => SettingsHttpError::Bad(e.to_string()),
        ProviderSettingError::Serialize(e) => {
            SettingsHttpError::Bad(format!("serialize provider setting: {e}"))
        }
        ProviderSettingError::AlreadyExists { provider_id } => SettingsHttpError::Conflict(
            format!("provider setting for provider_id {provider_id:?} already exists"),
        ),
        ProviderSettingError::CorruptRow { key, source } => SettingsHttpError::Settings(
            SettingsError::CorruptRow(format!("provider setting {key:?}: {source}")),
        ),
        ProviderSettingError::Settings(e) => SettingsHttpError::Settings(e),
    }
}

/// `GET /provider_settings` on the wire. A corrupt row is a loud 500.
async fn fetch_provider_settings(
    settings: &SettingsDb,
) -> Result<Vec<ProviderSettingWire>, SettingsHttpError> {
    let entries = settings
        .provider_list()
        .await
        .map_err(provider_setting_http_error)?;
    Ok(entries
        .into_iter()
        .map(|entry| ProviderSettingWire {
            provider_id: entry.provider_id,
            setting: entry.setting,
            updated_at: entry.updated_at.unix_timestamp(),
            fault: entry.fault,
        })
        .collect())
}

/// `POST /provider_settings` on the wire: the core validates before any write.
async fn store_provider_setting(
    settings: &SettingsDb,
    wire: &ProviderSettingWire,
    create_only: bool,
) -> Result<(), SettingsHttpError> {
    settings
        .provider_set(&wire.provider_id, &wire.setting, create_only)
        .await
        .map_err(provider_setting_http_error)
}

/// `GET /provider_settings`: every declared endpoint, fully drained.
async fn provider_settings_list(
    State(state): State<RouterState>,
) -> Result<Json<Vec<ProviderSettingWire>>, SettingsHttpError> {
    Ok(Json(fetch_provider_settings(&state.settings).await?))
}

/// `POST /provider_settings`: upserts; `?create_only=true` requests an atomic
/// create (duplicate = typed 409). Invalid payload = 400 with no row.
async fn provider_settings_upsert(
    State(state): State<RouterState>,
    Query(params): Query<ModelSettingWriteParams>,
    WireJson(wire): WireJson<ProviderSettingWire>,
) -> Result<StatusCode, SettingsHttpError> {
    // Validate BEFORE taking the write-lock, so a pasted secret 400s without
    // contending the lock and without reaching serialization.
    wire.setting
        .validate(&wire.provider_id)
        .map_err(|e| SettingsHttpError::Bad(e.to_string()))?;
    let _write = state.settings_write.lock().await;
    store_provider_setting(&state.settings, &wire, params.create_only).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `?provider_id=<id>` for `DELETE /provider_settings`.
#[derive(Deserialize)]
struct ProviderIdParam {
    provider_id: String,
}

/// `DELETE /provider_settings?provider_id=<id>`: 204 removed, 404 absent.
async fn provider_settings_delete(
    State(state): State<RouterState>,
    Query(q): Query<ProviderIdParam>,
) -> Result<StatusCode, SettingsHttpError> {
    let _write = state.settings_write.lock().await;
    if state.settings.provider_delete(&q.provider_id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(SettingsHttpError::NotFound(format!(
            "no provider setting for provider_id {:?}",
            q.provider_id
        )))
    }
}

// ---------------------------------------------------------------------------
// The desktop layout row, mirroring the Tauri `hylla_ui_layout_*` commands so
// Playwright drives the same store the app does.
// ---------------------------------------------------------------------------

/// `GET /ui_layout`: the saved layout, or `null` when none is saved. A row that
/// is not a valid layout is a loud 500, never read as absent.
async fn ui_layout_get(
    State(state): State<RouterState>,
) -> Result<Json<Option<WorkbenchLayout>>, SettingsHttpError> {
    Ok(Json(state.settings.workbench().await?))
}

/// `?session=<name>` on a `/recovery*` route: which session's store it uses.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoverySessionQuery {
    session: Option<String>,
}

/// Which recovery store a request reaches.
enum RecoveryScope {
    Shared(Arc<hylla_recovery::Store>),
    Session(Arc<RecoverySessions>, String),
}

impl RecoveryScope {
    /// The store; a session's own is opened here, on the disk's thread.
    fn open(&self) -> Result<Arc<hylla_recovery::Store>, hylla_recovery::StoreError> {
        match self {
            Self::Shared(store) => Ok(store.clone()),
            Self::Session(sessions, name) => sessions.store(name),
        }
    }
}

/// The store a request reaches, or the refusal: 501 for a host without one,
/// 400 for a session name that is not a plain folder name.
fn recovery_store(
    state: &RouterState,
    q: RecoverySessionQuery,
) -> Result<RecoveryScope, SettingsHttpError> {
    let Some(session) = q.session else {
        return state
            .recovery
            .clone()
            .map(RecoveryScope::Shared)
            .ok_or_else(|| SettingsHttpError::NotHosted(NO_RECOVERY.to_owned()));
    };
    if !valid_session(&session) {
        return Err(SettingsHttpError::Bad(format!(
            "a recovery session is 1 to 64 letters, digits or dashes; got {session:?}"
        )));
    }
    let sessions = state
        .recovery_sessions
        .clone()
        .ok_or_else(|| SettingsHttpError::NotHosted(NO_RECOVERY_SESSIONS.to_owned()))?;
    Ok(RecoveryScope::Session(sessions, session))
}

/// Runs one store call off the async threads: it waits on the disk.
async fn on_disk<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, hylla_recovery::StoreError> + Send + 'static,
) -> Result<T, SettingsHttpError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| {
            SettingsHttpError::Internal(format!("the recovery store's thread ended: {e}"))
        })?
        .map_err(|e| SettingsHttpError::Internal(e.to_string()))
}

/// `GET /recovery`: every kept box, and the asking page's epoch.
async fn recovery_load(
    State(state): State<RouterState>,
    Query(q): Query<RecoverySessionQuery>,
) -> Result<Json<hylla_recovery::Loaded>, SettingsHttpError> {
    let scope = recovery_store(&state, q)?;
    Ok(Json(on_disk(move || scope.open()?.load()).await?))
}

/// `POST /recovery_write`: keeps one box whole; answered once it is on disk.
async fn recovery_write(
    State(state): State<RouterState>,
    Query(q): Query<RecoverySessionQuery>,
    WireJson(body): WireJson<RecoveryWrite>,
) -> Result<Json<hylla_recovery::WriteAnswer>, SettingsHttpError> {
    let scope = recovery_store(&state, q)?;
    Ok(Json(
        on_disk(move || {
            let store = scope.open()?;
            hylla_recovery::answer_write(&store, &body.record)
        })
        .await?,
    ))
}

/// `POST /recovery_delete`: removes a box's record if it still holds the
/// words that were sent.
async fn recovery_delete(
    State(state): State<RouterState>,
    Query(q): Query<RecoverySessionQuery>,
    WireJson(body): WireJson<RecoveryDelete>,
) -> Result<Json<hylla_recovery::DeleteAnswer>, SettingsHttpError> {
    let scope = recovery_store(&state, q)?;
    Ok(Json(
        on_disk(move || {
            let store = scope.open()?;
            hylla_recovery::answer_delete(&store, &body.key, body.sent)
        })
        .await?,
    ))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoveryWrite {
    record: hylla_recovery::Record,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoveryDelete {
    key: String,
    sent: hylla_recovery::Generation,
}

/// `POST /ui_layout`: saves the layout whole. Invalid = 400 with nothing written.
async fn ui_layout_set(
    State(state): State<RouterState>,
    WireJson(layout): WireJson<WorkbenchLayout>,
) -> Result<StatusCode, SettingsHttpError> {
    let _write = state.settings_write.lock().await;
    state
        .settings
        .workbench_set(&layout)
        .await
        .map_err(|e| match e {
            WorkbenchError::Invalid(_) => SettingsHttpError::Bad(e.to_string()),
            WorkbenchError::Settings(e) => SettingsHttpError::Settings(e),
        })?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /ui_layout`: forgets the saved layout; the body says whether one existed.
async fn ui_layout_reset(
    State(state): State<RouterState>,
) -> Result<Json<bool>, SettingsHttpError> {
    let _write = state.settings_write.lock().await;
    Ok(Json(state.settings.workbench_reset().await?))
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
/// [`WorkflowDefinition::load_stored`]'s read gates. `GET /workflow_def` is the gated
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
        e if is_author_error(&e) => SettingsHttpError::Bad(e.to_string()),
        WorkflowPersistError::Settings(e)
        | WorkflowPersistError::Composite(CompositeError::Settings(e)) => {
            SettingsHttpError::Settings(e)
        }
        e => SettingsHttpError::Settings(SettingsError::CorruptRow(e.to_string())),
    }
}

/// True when the AUTHOR of a declaration or a stored composite can fix the
/// refusal: a 400 on every surface that reads a definition.
///
/// A composite a declaration named but no stored row declares, and a stored
/// composite row nothing admits, are the author's error exactly like a
/// validation violation. A `settings.db` read failure underneath is NOT: it is
/// storage, and a 400 would tell the client to fix a declaration that is fine.
/// Exhaustive with no wildcard, so a new variant must be classified to compile.
fn is_author_error(err: &WorkflowPersistError) -> bool {
    match err {
        WorkflowPersistError::Invalid(_) | WorkflowPersistError::SchemaVersionMismatch { .. } => {
            true
        }
        WorkflowPersistError::Composite(c) => match c {
            CompositeError::Settings(_) => false,
            CompositeError::UnknownComposite { .. }
            | CompositeError::UnboundParameter { .. }
            | CompositeError::Malformed { .. }
            | CompositeError::SchemaVersionMismatch { .. }
            | CompositeError::Json(_)
            | CompositeError::NameMismatch { .. }
            | CompositeError::StoredRow { .. } => true,
        },
        // A stored row no write path could have produced is corruption: 500.
        WorkflowPersistError::Settings(_)
        | WorkflowPersistError::Json(_)
        | WorkflowPersistError::EnvelopeMismatch { .. }
        | WorkflowPersistError::CorruptDefinition { .. } => false,
    }
}

/// `GET /workflow`: every declared definition, fully drained (definition sets
/// are small — no `limit`, so no cap to report).
async fn workflow_list(
    State(state): State<RouterState>,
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
    State(state): State<RouterState>,
    WireJson(body): WireJson<serde_json::Value>,
) -> Result<StatusCode, SettingsHttpError> {
    let def: WorkflowDefinition = serde_json::from_value(body).map_err(|e| {
        SettingsHttpError::Bad(format!(
            "workflow definition is not a valid DAG document: {e}"
        ))
    })?;
    // The shape 400 above stays lock-free.
    let _write = state.settings_write.lock().await;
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
/// Reads through [`WorkflowDefinition::load_stored`] — the same call a run
/// resolves with — so a declaration naming `judge`, `fusion` or a composite the
/// user stored reads back as the graph that WOULD run, and a stored body that no
/// longer parses, resolves, agrees with its envelope, or validates is surfaced
/// loud instead of handed back. The body served is the RESOLVED definition.
async fn workflow_get(
    State(state): State<RouterState>,
    Query(q): Query<WorkflowIdParam>,
) -> Result<Json<Option<serde_json::Value>>, SettingsHttpError> {
    let loaded = WorkflowDefinition::load_stored(&state.settings, &q.id)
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

/// One `agent_routes` row on the wire (the declared `agent_type` binding);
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
    /// Required, as every declared column below: the write replaces the row, so
    /// a default would silently strip what is stored.
    upstream_args: Vec<String>,
    upstream_env_names: Vec<String>,
    /// Required key, nullable value: `null` is no declaration, `""` names the
    /// empty-named asset, and an omitted key is refused rather than read as
    /// either.
    #[serde(deserialize_with = "Option::deserialize")]
    deny_set_ref: Option<String>,
    /// Required key, nullable value: `null` declares no effort; an omitted key is refused so a
    /// write cannot silently drop a stored one.
    #[serde(deserialize_with = "Option::deserialize")]
    effort: Option<String>,
    #[serde(default)]
    updated_at: i64,
}

impl AgentRouteWire {
    /// [`AgentRouteRow`] → wire. The wire names a profile on every route, so
    /// a stored route with none is refused rather than given a name nobody
    /// declared; no write stores such a route today.
    fn from_row(r: AgentRouteRow) -> Result<Self, SettingsError> {
        let profile_name = r.profile()?.to_owned();
        Ok(AgentRouteWire {
            agent_type: r.agent_type,
            kind: r.kind,
            profile_name,
            model: r.model,
            base_policy_ref: r.base_policy_ref,
            upstream_command: r.upstream_command,
            upstream_args: r.upstream_args,
            upstream_env_names: r.upstream_env_names,
            deny_set_ref: r.deny_set_ref,
            effort: r.effort,
            updated_at: r.updated_at.unix_timestamp(),
        })
    }

    /// Wire → [`AgentRouteRow`]. `updated_at` is copied from the captured
    /// `donor` (its type is un-nameable here, same workaround as
    /// [`HarnessWire`]); `routes_set` restamps before the row lands.
    fn into_row(self, donor: &HarnessProfile) -> AgentRouteRow {
        AgentRouteRow {
            agent_type: self.agent_type,
            kind: self.kind,
            profile_name: Some(self.profile_name),
            model: self.model,
            base_policy_ref: self.base_policy_ref,
            upstream_command: self.upstream_command,
            upstream_args: self.upstream_args,
            upstream_env_names: self.upstream_env_names,
            updated_at: donor.updated_at,
            deny_set_ref: self.deny_set_ref,
            effort: self.effort,
            max_turns: None,
        }
    }
}

/// `GET /routes`: every declared route ordered by `agent_type`, fully drained.
async fn routes_list(
    State(state): State<RouterState>,
) -> Result<Json<Vec<AgentRouteWire>>, SettingsHttpError> {
    let listing = state.settings.routes_list(None).await?;
    Ok(Json(
        listing
            .items
            .into_iter()
            .map(AgentRouteWire::from_row)
            .collect::<Result<_, _>>()?,
    ))
}

/// `POST /routes`: declares a route (upsert on `agent_type`).
///
/// An `upstream_env_names` element that is not a canonical variable NAME is a
/// 400 raised before serialization, so a pasted secret VALUE never reaches
/// disk; the refusal names the column and position and never the element. An
/// `agent_type` that could not serve as a lookup key is the same 400 class.
async fn routes_set(
    State(state): State<RouterState>,
    WireJson(wire): WireJson<AgentRouteWire>,
) -> Result<StatusCode, SettingsHttpError> {
    let row = wire.into_row(&state.harness_ts_donor);
    let _write = state.settings_write.lock().await;
    state.settings.routes_set(&row).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    //! Wire-mapping and handler cover against a REAL in-memory `SettingsDb` and
    //! corpus: token↔enum parsing (loud on unknown), the typed-error → HTTP
    //! status map, and the declaration doors. Full CRUD over a bound socket is
    //! exercised by the devserver integration tests.

    use super::*;
    use axum::body::Body;
    use hylla_storage::{ArtifactMeta, Storage};
    use hylla_storage_sqlite::SqliteStorage;

    use crate::LiveFeApi;

    async fn empty_work() -> WorkGraph {
        WorkGraph::from_storage(Arc::new(
            SqliteStorage::open_in_memory_as(hylla_storage_sqlite::StoreRole::Work)
                .await
                .expect("work"),
        ))
        .await
        .expect("work schema")
    }

    /// Every byte of `text` but a letter or digit as `%XX`, for a query value.
    fn query_value(text: &str) -> String {
        text.bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() {
                    char::from(b).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect()
    }

    /// Every file under `dir`, at any depth.
    fn files_in(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).expect("dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                out.extend(files_in(&path));
            } else {
                out.push(path);
            }
        }
        out.sort();
        out
    }

    /// Every route that names a place on the computer for a new attachment
    /// refuses one outside the folders open on this host, in the words the
    /// desktop uses, before anything is read or written; a link inside an open
    /// folder that leads out of it is outside. Inside one, the same request
    /// goes ahead. A host that opened no folder refuses every place.
    #[tokio::test]
    async fn new_attachment_routes_refuse_places_outside_the_open_folders() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        settings
            .seed_default_attachment_limits()
            .await
            .expect("limits");
        settings
            .seed_default_attachment_folder()
            .await
            .expect("folder");
        let root = tempfile::tempdir().expect("root");
        let real = std::fs::canonicalize(root.path()).expect("real");
        let (open, closed) = (real.join("open"), real.join("closed"));
        for repo in [&open, &closed] {
            std::fs::create_dir_all(repo.join(".git")).expect("git");
            std::fs::create_dir_all(repo.join("src")).expect("src");
        }
        let secret = closed.join("secret.txt");
        std::fs::write(&secret, b"outside-the-open-folders-7b2e").expect("secret");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&closed, open.join("src/leads-out")).expect("link");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let state = RouterState::new(api, settings, empty_work().await)
            .await
            .expect("state");
        let unopened = router(state.clone());
        let app = router(state.with_open_folders(
            crate::attachment_save::OpenFolders::new([open.clone()]).expect("open folders"),
        ));

        async fn call(app: &Router, request: Request) -> (StatusCode, serde_json::Value) {
            let response = oneshot(app.clone(), request).await.expect("infallible");
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
                .await
                .expect("body");
            (
                status,
                serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
            )
        }
        let place = |dir: &std::path::Path| {
            axum::http::Request::get(format!(
                "/attachment_place?dir={}",
                query_value(&dir.display().to_string())
            ))
            .body(Body::empty())
            .expect("request")
        };
        let save = |dir: &std::path::Path| {
            let part = serde_json::json!({
                "upload": "u-1",
                "dir": dir.display().to_string(),
                "name": "photo.png",
                "offset": 0,
                "total": 4,
            });
            axum::http::Request::post(format!(
                "/attachment_save?part={}",
                query_value(&part.to_string())
            ))
            .body(Body::from(&b"\x89PNG"[..]))
            .expect("request")
        };
        let post = |uri: &str, body: serde_json::Value| {
            axum::http::Request::post(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .expect("request")
        };
        let outside = |what: &str, path: &std::path::Path| {
            serde_json::json!({
                "error": format!("That {what} is outside the folders open in Hylla."),
                "detail": format!(
                    "{}: {}",
                    if what == "file" { "File" } else { "Folder" },
                    path.display()
                ),
                "open_folder": path.display().to_string(),
            })
        };

        let refused = vec![
            (
                place(&closed.join("src")),
                outside("folder", &closed.join("src")),
            ),
            (
                place(&open.join("src/leads-out/src")),
                outside("folder", &open.join("src/leads-out/src")),
            ),
            (
                save(&closed.join("src")),
                outside("folder", &closed.join("src")),
            ),
            (
                post(
                    "/attachment_place_choose",
                    serde_json::json!({ "project": closed, "folder": null }),
                ),
                outside("folder", &closed),
            ),
            (
                post(
                    "/attachment_place_choose",
                    serde_json::json!({ "project": open, "folder": closed.join("files") }),
                ),
                outside("folder", &closed.join("files")),
            ),
            // Below a folder that does not exist yet, `..` is not resolved, so
            // the nearest part that exists is inside; the folder made later
            // would climb out to `closed`.
            (
                post(
                    "/attachment_place_choose",
                    serde_json::json!({
                        "project": open,
                        "folder": open.join("not-yet/../../closed/files"),
                    }),
                ),
                outside("folder", &open.join("not-yet/../../closed/files")),
            ),
            (
                post(
                    "/card_attach",
                    serde_json::json!({ "card_id": "card", "paths": [secret] }),
                ),
                outside("file", &secret),
            ),
            (
                post(
                    "/card_answer",
                    serde_json::json!({
                        "card_id": "card",
                        "question_id": "question",
                        "text": "This one.",
                        "to": ["someone"],
                        "attachments": [open.join("src/leads-out/secret.txt")],
                    }),
                ),
                outside("file", &open.join("src/leads-out/secret.txt")),
            ),
            (
                post(
                    "/card_create",
                    serde_json::json!({
                        "key": "k", "title": "T", "column": "todo", "to": ["someone"],
                        "attachments": [secret],
                    }),
                ),
                outside("file", &secret),
            ),
            (
                post(
                    "/card_comment",
                    serde_json::json!({
                        "card_id": "card", "key": "c", "text": "Look.", "to": ["someone"],
                        "attachments": [open.join("src/leads-out/secret.txt")],
                    }),
                ),
                outside("file", &open.join("src/leads-out/secret.txt")),
            ),
            // A file a link names is a path the caller names too.
            (
                post(
                    "/card_create",
                    serde_json::json!({
                        "key": "k", "title": "T", "column": "todo", "to": ["someone"],
                        "links": [{"key": "r1", "target": {"kind": "file", "path": secret}}],
                    }),
                ),
                outside("file", &secret),
            ),
            (
                post(
                    "/card_comment",
                    serde_json::json!({
                        "card_id": "card", "key": "c", "text": "Look.", "to": ["someone"],
                        "links": [{"key": "r1", "target": {"kind": "file", "path": secret}}],
                    }),
                ),
                outside("file", &secret),
            ),
            (
                post(
                    "/card_answer",
                    serde_json::json!({
                        "card_id": "card", "question_id": "question", "text": "This one.",
                        "to": ["someone"],
                        "links": [{"key": "r1", "target": {"kind": "file", "path": secret}}],
                    }),
                ),
                outside("file", &secret),
            ),
            (
                post("/link_probe", serde_json::json!({ "path": secret })),
                outside("file", &secret),
            ),
            (
                post(
                    "/card_edit",
                    serde_json::json!({
                        "card_id": "card", "card_version": "v", "body": "Look.",
                        "links": [{"key": "r1", "target": {"kind": "file", "path": secret}}],
                    }),
                ),
                outside("file", &secret),
            ),
        ];
        for (request, want) in refused {
            let uri = request.uri().to_string();
            assert_eq!(
                call(&app, request).await,
                (StatusCode::FORBIDDEN, want),
                "{uri}"
            );
        }
        assert_eq!(
            files_in(&closed),
            vec![secret.clone()],
            "nothing was written outside the open folders"
        );

        // Inside the open folder the same requests go ahead.
        let (status, body) = call(&app, place(&open.join("src"))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            body["folder"],
            open.join(".hylla/attachments").display().to_string()
        );
        let (status, body) = call(&app, save(&open.join("src"))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            std::fs::read(open.join(".hylla/attachments/photo.png")).expect("saved"),
            b"\x89PNG"
        );
        // Past the folder check, a host that runs no workflows says so.
        let (status, _) = call(
            &app,
            post(
                "/card_attach",
                serde_json::json!({
                    "card_id": "card",
                    "paths": [open.join(".hylla/attachments/photo.png")],
                }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_IMPLEMENTED);

        // A host that opened no folder refuses even that one.
        let (status, body) = call(&unopened, place(&open.join("src"))).await;
        assert_eq!(
            (status, body),
            (StatusCode::FORBIDDEN, outside("folder", &open.join("src")))
        );
    }

    /// `GET /attachment` serves an attachment's bytes by its id alone, 404s any
    /// other id, and 409s a file changed since it was attached.
    #[tokio::test]
    async fn attachment_route_serves_by_id_and_refuses_other_ids_and_changes() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        settings
            .seed_default_attachment_limits()
            .await
            .expect("seed limits");
        let policy = hylla_work::AttachPolicy::new(
            settings
                .attachment_limits()
                .await
                .expect("read limits")
                .expect("seeded")
                .max_bytes,
        );
        let work = empty_work().await;
        let card = work
            .create_card(
                hylla_work::NewCard {
                    key: "c".into(),
                    author: hylla_work::Author::new("orch").expect("author"),
                    title: "C".into(),
                    column: "todo".into(),
                    body: "b".into(),
                    to: Vec::new(),
                },
                &hylla_work::DeclaredColumns::new(["todo"]).expect("cols"),
            )
            .await
            .expect("card");
        let dir = tempfile::tempdir().expect("dir");
        let png = dir.path().join("shot.png");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\nbody").expect("png");
        let attached = work
            .attach(
                &card.id,
                hylla_work::Author::new("orch").expect("author"),
                hylla_work::AttachmentFile::probe(&png, None, &policy).expect("probe"),
            )
            .await
            .expect("attach");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(RouterState::new(api, settings, work).await.expect("state"));
        let get = |id: &str| {
            let uri = format!("/attachment?id={}", urlencoding(id));
            oneshot(
                app.clone(),
                axum::http::Request::get(uri)
                    .body(Body::empty())
                    .expect("request"),
            )
        };

        // Not yet trusted: a 403 whose body is the prompt's facts, no bytes.
        let asked = get(attached.id.as_str()).await.expect("infallible");
        assert_eq!(asked.status(), StatusCode::FORBIDDEN);
        let body: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(asked.into_body(), 64 * 1024)
                .await
                .expect("body"),
        )
        .expect("a JSON refusal");
        assert_eq!(
            body["error"],
            "The file shot.png is outside every folder you trust. Hylla asks first."
        );
        assert_eq!(body["trust"]["state"], "unknown");
        assert_eq!(body["trust"]["attached_by"], "orch");
        assert_eq!(body["trust"]["card_title"], "C");
        assert_eq!(
            body["trust"]["path"].as_str().map(std::path::Path::new),
            png.canonicalize().ok().as_deref()
        );
        let answer = |id: &str, decision: &str| {
            oneshot(
                app.clone(),
                axum::http::Request::post("/attachment_trust")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({"id": id, "decision": decision}).to_string(),
                    ))
                    .expect("request"),
            )
        };
        for (id, decision, status) in [
            (attached.id.as_str(), "unknown", StatusCode::BAD_REQUEST),
            (attached.id.as_str(), "yes", StatusCode::BAD_REQUEST),
            (card.id.as_str(), "trusted", StatusCode::NOT_FOUND),
            (attached.id.as_str(), "denied", StatusCode::OK),
        ] {
            let got = answer(id, decision).await.expect("infallible");
            assert_eq!(got.status(), status, "{id} {decision}");
        }
        let denied = get(attached.id.as_str()).await.expect("infallible");
        assert_eq!(denied.status(), StatusCode::FORBIDDEN);
        let trusted = answer(attached.id.as_str(), "trusted")
            .await
            .expect("infallible");
        assert_eq!(trusted.status(), StatusCode::OK);

        // The facts alone, by GET on the same path: the path and the answer.
        let facts = |id: &str| {
            let uri = format!("/attachment_trust?id={}", urlencoding(id));
            oneshot(
                app.clone(),
                axum::http::Request::get(uri)
                    .body(Body::empty())
                    .expect("request"),
            )
        };
        let read = facts(attached.id.as_str()).await.expect("infallible");
        assert_eq!(read.status(), StatusCode::OK);
        let body: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(read.into_body(), 64 * 1024)
                .await
                .expect("body"),
        )
        .expect("the facts");
        assert_eq!(body["state"], "trusted");
        assert_eq!(
            body["path"].as_str().map(std::path::Path::new),
            png.canonicalize().ok().as_deref()
        );
        let none = facts(card.id.as_str()).await.expect("infallible");
        assert_eq!(none.status(), StatusCode::NOT_FOUND);

        let ok = get(attached.id.as_str()).await.expect("infallible");
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(ok.headers()[header::CONTENT_TYPE], "image/png");
        let bytes = axum::body::to_bytes(ok.into_body(), 64 * 1024)
            .await
            .expect("body");
        assert_eq!(&bytes[..], b"\x89PNG\r\n\x1a\nbody");

        for other in [card.id.as_str(), png.to_str().expect("utf8")] {
            let refused = get(other).await.expect("infallible");
            assert_eq!(refused.status(), StatusCode::NOT_FOUND, "{other}");
        }

        std::fs::write(&png, b"\x89PNG\r\n\x1a\nBODY").expect("edit");
        let changed = get(attached.id.as_str()).await.expect("infallible");
        assert_eq!(changed.status(), StatusCode::CONFLICT);
        let bytes = axum::body::to_bytes(changed.into_body(), 64 * 1024)
            .await
            .expect("body");
        let body: serde_json::Value = serde_json::from_slice(&bytes).expect("a JSON refusal");
        assert_eq!(
            body["error"],
            "The file shot.png changed after it was attached. Attach it again to share the new version."
        );
        let detail = body["detail"].as_str().expect("the path waits behind More");
        assert!(detail.contains("shot.png"), "{detail}");

        // Followed as a link, the edited file still sits in the folder the
        // yes trusted, so it is not asked about again; gone,
        // it is a refusal in words, never a server fault.
        let edited = facts(attached.id.as_str()).await.expect("infallible");
        assert_eq!(edited.status(), StatusCode::OK);
        let body: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(edited.into_body(), 64 * 1024)
                .await
                .expect("body"),
        )
        .expect("the facts");
        assert_eq!(body["state"], "trusted");
        std::fs::remove_file(&png).expect("remove");
        let gone = facts(attached.id.as_str()).await.expect("infallible");
        assert_eq!(gone.status(), StatusCode::CONFLICT);
        let body: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(gone.into_body(), 64 * 1024)
                .await
                .expect("body"),
        )
        .expect("a JSON refusal");
        assert_eq!(
            body["error"],
            "The file shot.png can't be read where it was attached. Select More to see why."
        );
    }

    /// With no size limit declared, `GET /attachment` is the same refusal the
    /// desktop app gives, a 409 in plain words, never a 500.
    #[tokio::test]
    async fn attachment_route_refuses_an_undeclared_limit_as_the_app_does() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        assert!(settings.attachment_limits().await.expect("read").is_none());
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings, empty_work().await)
                .await
                .expect("state"),
        );
        let uri = format!(
            "/attachment?id={}",
            urlencoding("hylla.work@main/attachment/any")
        );
        let refused = oneshot(
            app,
            axum::http::Request::get(uri)
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("infallible");
        assert_eq!(refused.status(), StatusCode::CONFLICT);
        let bytes = axum::body::to_bytes(refused.into_body(), 64 * 1024)
            .await
            .expect("body");
        let body: serde_json::Value = serde_json::from_slice(&bytes).expect("a JSON refusal");
        let want =
            crate::work_board::attachment_refusal(&KanbanBoardError::AttachmentLimitsUndeclared);
        assert_eq!(body, serde_json::to_value(&want).expect("json"));
    }

    /// The devserver reads and sets the attachment size limit the attach
    /// path checks; a zero is refused with the prior limit left in place.
    #[tokio::test]
    async fn attachment_limits_routes_read_and_set_the_declared_limit() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings.clone(), empty_work().await)
                .await
                .expect("state"),
        );
        let body = |r: Response| async move {
            let status = r.status();
            let bytes = axum::body::to_bytes(r.into_body(), 64 * 1024)
                .await
                .expect("body");
            (status, String::from_utf8_lossy(&bytes).into_owned())
        };
        let get = || {
            oneshot(
                app.clone(),
                axum::http::Request::get("/attachment_limits")
                    .body(Body::empty())
                    .expect("request"),
            )
        };
        let set = |json: &'static str| {
            oneshot(
                app.clone(),
                axum::http::Request::post("/attachment_limits_set")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(json))
                    .expect("request"),
            )
        };

        assert_eq!(
            body(get().await.expect("infallible")).await,
            (StatusCode::OK, r#"{"limits":null}"#.to_owned())
        );
        assert_eq!(
            body(set(r#"{"max_bytes":4096}"#).await.expect("infallible")).await,
            (StatusCode::OK, r#"{"max_bytes":4096}"#.to_owned())
        );
        let (status, _) = body(set(r#"{"max_bytes":0}"#).await.expect("infallible")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            body(get().await.expect("infallible")).await,
            (
                StatusCode::OK,
                r#"{"limits":{"max_bytes":4096}}"#.to_owned()
            )
        );
        assert_eq!(
            settings
                .attachment_limits()
                .await
                .expect("read")
                .map(|l| l.max_bytes.get()),
            Some(4096),
            "the row the attach path reads"
        );
    }

    /// The devserver reads and sets the per-model concept-link thresholds the
    /// linker reads; a score outside 0 to 1 is a 400 naming the field, a body
    /// that leaves out the row it read is refused, and a write built on an
    /// older read is a 409 the client can tell by its field. Writers racing
    /// from one read: exactly one lands. Each refusal leaves the row in place.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concept_analogy_policy_routes_read_and_set_the_declared_row() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings.clone(), empty_work().await)
                .await
                .expect("state"),
        );
        let body = |r: Response| async move {
            let status = r.status();
            let bytes = axum::body::to_bytes(r.into_body(), 64 * 1024)
                .await
                .expect("body");
            (status, String::from_utf8_lossy(&bytes).into_owned())
        };
        let get = || {
            oneshot(
                app.clone(),
                axum::http::Request::get("/concept_analogy_policy")
                    .body(Body::empty())
                    .expect("request"),
            )
        };
        let send = |json: String| {
            oneshot(
                app.clone(),
                axum::http::Request::post("/concept_analogy_policy_set")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(json))
                    .expect("request"),
            )
        };
        let set = |policy: &str, expected: &str| {
            send(format!(r#"{{"policy":{policy},"expected":{expected}}}"#))
        };
        const ROW: &str = r#"{"thresholds":{"m":{"embed":0.25,"judge":0.75}},"budget":4}"#;

        assert_eq!(
            body(get().await.expect("infallible")).await,
            (StatusCode::OK, "null".to_owned())
        );
        let (status, refusal) = body(
            send(format!(r#"{{"policy":{ROW}}}"#))
                .await
                .expect("infallible"),
        )
        .await;
        assert!(status.is_client_error(), "{status}: {refusal}");
        assert!(refusal.contains("expected"), "{refusal}");
        assert_eq!(
            body(get().await.expect("infallible")).await,
            (StatusCode::OK, "null".to_owned()),
            "a body naming no read wrote"
        );
        assert_eq!(
            body(set(ROW, "null").await.expect("infallible")).await,
            (StatusCode::OK, ROW.to_owned())
        );
        let (status, refusal) = body(
            set(
                r#"{"thresholds":{"m":{"embed":1.25,"judge":0.75}},"budget":4}"#,
                ROW,
            )
            .await
            .expect("infallible"),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refusal}");
        assert!(refusal.contains("embed"), "{refusal}");
        let (status, refusal) = body(set(ROW, "null").await.expect("infallible")).await;
        assert_eq!(status, StatusCode::CONFLICT, "{refusal}");
        let refusal: serde_json::Value = serde_json::from_str(&refusal).expect("json");
        assert_eq!(
            refusal["changed_elsewhere"],
            serde_json::json!(true),
            "{refusal}"
        );
        assert_eq!(
            body(get().await.expect("infallible")).await,
            (StatusCode::OK, ROW.to_owned())
        );

        // Ten writers from one read, each adding its own model.
        let racers = (0..10).map(|i| {
            let policy = format!(
                r#"{{"thresholds":{{"m":{{"embed":0.25,"judge":0.75}},"w{i}":{{"embed":0.1,"judge":0.1}}}},"budget":4}}"#
            );
            let call = set(&policy, ROW);
            async move { (i, body(call.await.expect("infallible")).await) }
        });
        let answers = futures::future::join_all(racers).await;
        let won: Vec<usize> = answers
            .iter()
            .filter(|(_, (s, _))| *s == StatusCode::OK)
            .map(|(i, _)| *i)
            .collect();
        assert_eq!(won.len(), 1, "exactly one writer lands: {answers:?}");
        for (i, (status, text)) in &answers {
            if !won.contains(i) {
                assert_eq!(*status, StatusCode::CONFLICT, "writer {i}: {text}");
                assert!(
                    text.contains("\"changed_elsewhere\":true"),
                    "writer {i}: {text}"
                );
            }
        }
        let kept = settings
            .concept_analogy_policy()
            .await
            .expect("read")
            .expect("row");
        assert!(kept.thresholds.get(&format!("w{}", won[0])).is_ok());
        assert_eq!(kept.thresholds.iter().count(), 2, "the winner's row, whole");
        assert_eq!(
            settings
                .concept_analogy_policy()
                .await
                .expect("read")
                .map(|p| p.budget.get()),
            Some(4),
            "the row the linker reads"
        );
    }

    /// The page's unsent words go through the devserver to the same store the
    /// desktop keeps: a write is kept, a reloaded page's late write is refused
    /// as stale, a send removes only what it sent, and a host with no data
    /// root refuses (501) rather than say a box is kept.
    #[tokio::test]
    async fn recovery_routes_keep_a_box_and_refuse_a_late_older_write() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let dir = tempfile::tempdir().expect("drafts");
        let state = RouterState::new(api, settings, empty_work().await)
            .await
            .expect("state");
        let rootless = router(state.clone());
        let store =
            hylla_recovery::Store::open(dir.path(), hylla_recovery::unprotected).expect("store");
        let app = router(state.with_recovery(store));
        let call = |app: &Router, req: axum::http::Request<Body>| {
            let app = app.clone();
            async move {
                let r = oneshot(app, req).await.expect("infallible");
                let status = r.status();
                let bytes = axum::body::to_bytes(r.into_body(), 64 * 1024)
                    .await
                    .expect("body");
                let json: serde_json::Value =
                    serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
                (status, json)
            }
        };
        let load = || {
            axum::http::Request::get("/recovery")
                .body(Body::empty())
                .expect("req")
        };
        let post = |path: &str, json: serde_json::Value| {
            axum::http::Request::post(path)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json.to_string()))
                .expect("req")
        };
        let write = |epoch: u64, text: &str| {
            post(
                "/recovery_write",
                serde_json::json!({ "record": {
                    "key": "comment/c1",
                    "generation": { "epoch": epoch, "seq": 1 },
                    "body": { "text": text },
                }}),
            )
        };

        let (status, _) = call(&rootless, load()).await;
        assert_eq!(status, StatusCode::NOT_IMPLEMENTED);

        let (_, first) = call(&app, load()).await;
        let (_, second) = call(&app, load()).await;
        let (old, new) = (
            first["epoch"].as_u64().unwrap(),
            second["epoch"].as_u64().unwrap(),
        );
        assert!(new > old);
        assert_eq!(call(&app, write(new, "newer")).await.1["kind"], "written");
        let late = call(&app, write(old, "older")).await.1;
        assert_eq!(late["kind"], "stale", "{late}");

        let (_, kept) = call(&app, load()).await;
        assert_eq!(kept["records"][0]["body"]["text"], "newer");

        let sent_old = post(
            "/recovery_delete",
            serde_json::json!({ "key": "comment/c1", "sent": { "epoch": old, "seq": 1 } }),
        );
        assert_eq!(call(&app, sent_old).await.1["kind"], "newer");
        let sent = post(
            "/recovery_delete",
            serde_json::json!({ "key": "comment/c1", "sent": { "epoch": new, "seq": 1 } }),
        );
        assert_eq!(call(&app, sent).await.1["kind"], "removed");
        assert_eq!(call(&app, load()).await.1["records"], serde_json::json!([]));
    }

    /// Two test browsers running at once each name a session, and neither
    /// sees nor overwrites the other's box, nor the shared store's. A host
    /// with no sessions refuses a named one rather than hand it the shared
    /// store, and a name that could reach outside its folder is refused.
    #[tokio::test]
    async fn recovery_sessions_keep_each_browser_apart() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let dir = tempfile::tempdir().expect("drafts");
        let shared =
            hylla_recovery::Store::open(dir.path().join("shared"), hylla_recovery::unprotected)
                .expect("store");
        let state = RouterState::new(api, settings, empty_work().await)
            .await
            .expect("state")
            .with_recovery(shared);
        let unsessioned = router(state.clone());
        let app = router(state.with_recovery_sessions(dir.path().join("sessions")));
        let call = |app: &Router, req: axum::http::Request<Body>| {
            let app = app.clone();
            async move {
                let r = oneshot(app, req).await.expect("infallible");
                let status = r.status();
                let bytes = axum::body::to_bytes(r.into_body(), 64 * 1024)
                    .await
                    .expect("body");
                let json: serde_json::Value =
                    serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
                (status, json)
            }
        };
        let load = |query: &str| {
            axum::http::Request::get(format!("/recovery{query}"))
                .body(Body::empty())
                .expect("req")
        };
        let write = |query: &str, epoch: u64, text: &str| {
            axum::http::Request::post(format!("/recovery_write{query}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({ "record": {
                        "key": "new-card",
                        "generation": { "epoch": epoch, "seq": 1 },
                        "body": { "title": text },
                    }})
                    .to_string(),
                ))
                .expect("req")
        };

        let a = call(&app, load("?session=ctx-a")).await.1["epoch"]
            .as_u64()
            .unwrap();
        let b = call(&app, load("?session=ctx-b")).await.1["epoch"]
            .as_u64()
            .unwrap();
        assert_eq!(
            call(&app, write("?session=ctx-a", a, "from a")).await.1["kind"],
            "written"
        );
        assert_eq!(
            call(&app, write("?session=ctx-b", b, "from b")).await.1["kind"],
            "written"
        );

        let (_, seen_a) = call(&app, load("?session=ctx-a")).await;
        let (_, seen_b) = call(&app, load("?session=ctx-b")).await;
        let (_, seen_shared) = call(&app, load("")).await;
        assert_eq!(
            seen_a["records"].as_array().map(Vec::len),
            Some(1),
            "{seen_a}"
        );
        assert_eq!(seen_a["records"][0]["body"]["title"], "from a");
        assert_eq!(seen_b["records"][0]["body"]["title"], "from b");
        assert_eq!(seen_shared["records"], serde_json::json!([]));

        let (status, _) = call(&unsessioned, load("?session=ctx-a")).await;
        assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
        let (status, _) = call(&app, load("?session=..")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = call(&app, load("?session=a%2Fb")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    /// The devserver reads and sets how long a session stays in the picker,
    /// refusing a window of no days with the prior one left in place; it
    /// takes off a session that has ended, refuses one that is connected
    /// (409, naming who holds it) or whose name an agent Hylla started holds
    /// (409, naming the agent), keeping it, and a host with no data root
    /// refuses every removal (501) rather than guess whether a session is
    /// connected.
    #[tokio::test]
    async fn board_sessions_routes_hold_the_window_and_remove_only_an_ended_session() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        settings
            .board_identity_bind("planner", "u-planner")
            .await
            .expect("bind");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let sessions = tempfile::tempdir().expect("sessions");
        let state = RouterState::new(api, settings.clone(), empty_work().await)
            .await
            .expect("state");
        let rootless = router(state.clone());
        let app = router(state.with_board_sessions(sessions.path().to_path_buf()));
        let body = |r: Response| async move {
            let status = r.status();
            let bytes = axum::body::to_bytes(r.into_body(), 64 * 1024)
                .await
                .expect("body");
            (status, String::from_utf8_lossy(&bytes).into_owned())
        };
        let post = |app: &Router, path: &'static str, json: &'static str| {
            oneshot(
                app.clone(),
                axum::http::Request::post(path)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(json))
                    .expect("request"),
            )
        };
        let get = || {
            oneshot(
                app.clone(),
                axum::http::Request::get("/board_sessions")
                    .body(Body::empty())
                    .expect("request"),
            )
        };

        assert_eq!(
            body(get().await.expect("infallible")).await,
            (StatusCode::OK, r#"{"sessions":null}"#.to_owned())
        );
        assert_eq!(
            body(
                post(&app, "/board_sessions_set", r#"{"shown_days":3}"#)
                    .await
                    .expect("infallible")
            )
            .await,
            (StatusCode::OK, r#"{"shown_days":3}"#.to_owned())
        );
        let (status, said) = body(
            post(&app, "/board_sessions_set", r#"{"shown_days":0}"#)
                .await
                .expect("infallible"),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{said}");
        assert_eq!(
            body(get().await.expect("infallible")).await,
            (
                StatusCode::OK,
                r#"{"sessions":{"shown_days":3}}"#.to_owned()
            )
        );

        let remove = r#"{"name":"planner"}"#;
        let (status, said) = body(
            post(&rootless, "/board_session_remove", remove)
                .await
                .expect("infallible"),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_IMPLEMENTED, "{said}");
        assert!(said.contains("no data root"), "{said}");

        let live = hylla_settings::claim_board_name(sessions.path(), "planner").expect("live");
        let (status, said) = body(
            post(&app, "/board_session_remove", remove)
                .await
                .expect("infallible"),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{said}");
        assert!(said.contains("planner is connected now"), "{said}");
        assert!(
            settings
                .board_identity("planner")
                .await
                .expect("read")
                .is_some(),
            "a connected session stays"
        );
        drop(live);
        let agent =
            crate::work_board::agent_hold::held_by_agent(&settings, "aaaaaa", "planner").await;
        let (status, said) = body(
            post(&app, "/board_session_remove", remove)
                .await
                .expect("infallible"),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{said}");
        assert!(
            said.contains("planner is held by an agent Hylla started")
                && said.contains("short id aaaaaa"),
            "{said}"
        );
        assert!(
            settings
                .board_identity("planner")
                .await
                .expect("read")
                .is_some(),
            "a session an agent holds stays"
        );
        crate::work_board::agent_hold::end(&settings, &agent).await;
        assert_eq!(
            body(
                post(&app, "/board_session_remove", remove)
                    .await
                    .expect("infallible")
            )
            .await,
            (StatusCode::OK, remove.to_owned())
        );
        assert_eq!(
            settings.board_identity("planner").await.expect("read"),
            None
        );
    }

    /// The test dev server holds names with no serve: held names are offered
    /// and listed as sessions; a name held twice is answered as held; a bad
    /// name holds and binds nothing; released names are not offered and stay
    /// removable. A host without the opt-in, or with no folder, answers 501.
    /// The lock read answers only on macOS, so whom the board offers is
    /// checked only there.
    #[cfg(feature = "devserver")]
    #[tokio::test]
    async fn test_name_holds_offer_names_until_released() {
        use crate::work_board::board_people;

        async fn post(app: &Router, path: &str, json: &str) -> (StatusCode, String) {
            let response = oneshot(
                app.clone(),
                axum::http::Request::post(path)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(json.to_owned()))
                    .expect("request"),
            )
            .await
            .expect("infallible");
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
                .await
                .expect("body");
            (status, String::from_utf8_lossy(&bytes).into_owned())
        }

        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        settings
            .seed_default_board_sessions()
            .await
            .expect("window");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let sessions = tempfile::tempdir().expect("sessions");
        let state = RouterState::new(api, settings.clone(), empty_work().await)
            .await
            .expect("state");
        let folderless = router(state.clone().with_test_name_holds());
        let with_folder = state.with_board_sessions(sessions.path().to_path_buf());
        let not_opted_in = router(with_folder.clone());
        let app = router(with_folder.with_test_name_holds());

        let three = r#"{"names":["held-a","held-b","held-c"]}"#;
        for (host, path) in [
            (&folderless, "/test_names_hold"),
            (&folderless, "/test_names_release"),
            (&not_opted_in, "/test_names_hold"),
            (&not_opted_in, "/test_names_release"),
        ] {
            let (status, said) = post(host, path, three).await;
            assert_eq!(status, StatusCode::NOT_IMPLEMENTED, "{path}: {said}");
            assert!(said.contains("no data root"), "{path}: {said}");
        }

        assert_eq!(
            post(&app, "/test_names_hold", three).await,
            (StatusCode::OK, three.to_owned())
        );
        let held = ["held-a", "held-b", "held-c"].map(str::to_owned).to_vec();
        let people = board_people(&settings, Some(sessions.path()))
            .await
            .expect("people");
        if cfg!(target_os = "macos") {
            assert_eq!(
                people.participants,
                held.iter()
                    .cloned()
                    .chain([hylla_work::DEVELOPER.to_owned()])
                    .collect::<Vec<_>>(),
                "the held names are offered"
            );
        }
        let mut listed = people.sessions.clone();
        listed.sort();
        assert_eq!(listed, held, "the held names are sessions");

        assert_eq!(
            post(&app, "/test_names_hold", r#"{"names":["held-a"]}"#).await,
            (StatusCode::OK, r#"{"names":["held-a"]}"#.to_owned()),
            "a name held twice is answered as held"
        );

        let (status, said) = post(&app, "/test_names_hold", r#"{"names":["held-d","Bad"]}"#).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{said}");
        assert!(
            said.contains("so no name was held"),
            "the names are checked before any lock: {said}"
        );
        assert_eq!(
            settings.board_identity("held-d").await.expect("read"),
            None,
            "a refused call binds nothing"
        );
        drop(
            hylla_settings::claim_board_name(sessions.path(), "held-d")
                .expect("a refused call holds nothing"),
        );

        assert_eq!(
            post(&app, "/test_names_release", three).await,
            (StatusCode::OK, three.to_owned())
        );
        assert_eq!(
            post(&app, "/test_names_release", r#"{"names":["never-held"]}"#).await,
            (StatusCode::OK, r#"{"names":[]}"#.to_owned()),
            "a name not held is no error"
        );
        let people = board_people(&settings, Some(sessions.path()))
            .await
            .expect("people");
        if cfg!(target_os = "macos") {
            assert_eq!(
                people.participants,
                vec![hylla_work::DEVELOPER.to_owned()],
                "released names are not offered"
            );
        }
        let mut listed = people.sessions;
        listed.sort();
        assert_eq!(listed, held, "released names stay removable");
    }

    /// The board search routes: a keyword search answers, vector is refused
    /// naming the setting while embeddings are off, a misspelt filter is a 400
    /// rather than dropped, and the setting reads and refuses as declared.
    #[tokio::test]
    async fn delivery_policy_http_preserves_refused_row() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings.clone(), empty_work().await)
                .await
                .expect("state"),
        );
        let valid = r#"{"skip_states":["waiting"],"skip_columns":[]}"#;
        for (payload, expected) in [
            (valid, StatusCode::OK),
            (
                r#"{"skip_states":["invalid"],"skip_columns":[]}"#,
                StatusCode::BAD_REQUEST,
            ),
            (
                r#"{"skip_states":[],"skip_columns":["unknown-column"]}"#,
                StatusCode::BAD_REQUEST,
            ),
        ] {
            let request = axum::http::Request::post("/board_delivery_settings")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(payload))
                .expect("request");
            let response = oneshot(app.clone(), request).await.expect("response");
            assert_eq!(response.status(), expected);
        }
        let request = axum::http::Request::get("/board_delivery_settings")
            .body(Body::empty())
            .expect("get");
        let response = oneshot(app, request).await.expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("body");
        let read: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(
            read["settings"],
            serde_json::from_str::<serde_json::Value>(valid).expect("valid")
        );
    }

    #[tokio::test]
    async fn board_search_routes_search_and_hold_the_setting() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        settings.seed_default_board_search().await.expect("seed");
        let work = empty_work().await;
        work.create_card(
            hylla_work::NewCard {
                key: "h".to_owned(),
                author: hylla_work::Author::new("person").expect("author"),
                title: "heron watch".to_owned(),
                column: "todo".to_owned(),
                body: "count the herons".to_owned(),
                to: Vec::new(),
            },
            &hylla_work::DeclaredColumns::new(["todo"]).expect("columns"),
        )
        .await
        .expect("card");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings.clone(), work)
                .await
                .expect("state"),
        );
        let call = |method: &str, path: &'static str, json: &'static str| {
            let request = axum::http::Request::builder()
                .method(method)
                .uri(path)
                .header(header::CONTENT_TYPE, "application/json")
                .body(if json.is_empty() {
                    Body::empty()
                } else {
                    Body::from(json)
                })
                .expect("request");
            let app = app.clone();
            async move {
                let r = oneshot(app, request).await.expect("infallible");
                let status = r.status();
                let bytes = axum::body::to_bytes(r.into_body(), 64 * 1024)
                    .await
                    .expect("body");
                (
                    status,
                    serde_json::from_slice::<serde_json::Value>(&bytes).unwrap_or_else(|_| {
                        serde_json::Value::String(String::from_utf8_lossy(&bytes).into_owned())
                    }),
                )
            }
        };

        let (status, found) = call("POST", "/board_search", r#"{"query":"herons"}"#).await;
        assert_eq!(status, StatusCode::OK, "{found}");
        assert_eq!(found["cards"][0]["key"], "h");
        assert_eq!(found["modes"], serde_json::json!(["keyword"]));

        let (status, refused) = call(
            "POST",
            "/board_search",
            r#"{"query":"herons","mode":"vector"}"#,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert!(refused.to_string().contains("board.search"), "{refused}");
        // Typed beside the words, so a screen says it in its own.
        assert_eq!(refused["refusal"], "embeddings_off", "{refused}");
        assert!(refused.get("field").is_none(), "{refused}");

        let (status, _) = call("POST", "/board_search", r#"{"colums":["todo"]}"#).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, read) = call("GET", "/board_search_settings", "").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(read["settings"]["embeddings"], false);

        let (status, _) = call(
            "POST",
            "/board_search_settings",
            r#"{"embeddings":false,"keyword_weight":0,"vector_weight":0,"search_deadline_ms":30000}"#,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, unnamed) = call(
            "POST",
            "/board_search_settings",
            r#"{"embeddings":true,"keyword_weight":1,"vector_weight":1,"search_deadline_ms":30000}"#,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "on with no model named");
        assert_eq!(unnamed["refusal"], "setting", "{unnamed}");
        assert_eq!(unnamed["field"], "embedding_model", "{unnamed}");
        let (status, set) = call(
            "POST",
            "/board_search_settings",
            r#"{"embeddings":false,"keyword_weight":0.5,"vector_weight":1,"search_deadline_ms":30000}"#,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{set}");
        assert_eq!(
            settings
                .board_search()
                .await
                .expect("read")
                .map(|s| s.keyword_weight),
            Some(0.5)
        );
        assert!(
            set.get("embed_comments").is_none(),
            "off is not sent: {set}"
        );

        let (status, set) = call(
            "POST",
            "/board_search_settings",
            r#"{"embeddings":false,"keyword_weight":0.5,"vector_weight":1,"search_deadline_ms":30000,"embed_comments":true}"#,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{set}");
        assert_eq!(set["embed_comments"], true, "{set}");
        let (status, read) = call("GET", "/board_search_settings", "").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(read["settings"]["embed_comments"], true, "{read}");

        // Left out, it keeps what is stored; an explicit false turns it off.
        let (status, set) = call(
            "POST",
            "/board_search_settings",
            r#"{"embeddings":false,"keyword_weight":0.25,"vector_weight":1,"search_deadline_ms":30000}"#,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{set}");
        assert_eq!(set["keyword_weight"], 0.25, "{set}");
        assert_eq!(set["embed_comments"], true, "omitted keeps it on: {set}");
        let (status, set) = call(
            "POST",
            "/board_search_settings",
            r#"{"embeddings":false,"keyword_weight":0.25,"vector_weight":1,"search_deadline_ms":30000,"embed_comments":false}"#,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{set}");
        assert!(set.get("embed_comments").is_none(), "off: {set}");
    }

    /// Saving the setting is no search: when the devserver cannot write its
    /// `work.db` while turning meaning on, Settings gets the host's own words
    /// as `other`, never a search that could not finish, and nothing is saved.
    #[tokio::test]
    async fn board_search_settings_route_keeps_the_settings_own_refusal_when_work_db_is_unwritable()
    {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut cascade = hylla_config::Cascade::new();
        hylla_config::push_shipped_defaults(&mut cascade).expect("the shipped defaults");
        cascade.push(
            hylla_config::Layer::defaults(
                "[models.embed_board]\nmodel = \"local/nomic-embed-text\"\nembedding_dim = 8\nmax_input_tokens = 8192\ntokenizer = \"cl100k_base\"\n\n[providers.local]\nbase_url = \"http://127.0.0.1:9/v1\"\nauth_mode = \"none\"\ntimeout_ms = 1000\nconnect_timeout_ms = 500\n",
            )
            .expect("model"),
        );
        let work_db = dir.path().join("work.db");
        let work = WorkGraph::open_at(
            &camino::Utf8PathBuf::from_path_buf(work_db.clone()).expect("utf8"),
            &cascade,
        )
        .await
        .expect("work.db");
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        settings.seed_default_board_search().await.expect("seed");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings.clone(), work)
                .await
                .expect("state")
                .with_board_cascade(cascade),
        );
        let read_only = |on: bool| {
            let mut perms = std::fs::metadata(&work_db).expect("work.db").permissions();
            perms.set_readonly(on);
            std::fs::set_permissions(&work_db, perms).expect("set work.db's permissions");
        };

        read_only(true);
        let response = oneshot(
            app,
            axum::http::Request::post("/board_search_settings")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"embeddings":true,"embedding_model":"embed_board","similarity_threshold":0.3,"keyword_weight":1,"vector_weight":1,"search_deadline_ms":30000}"#,
                ))
                .expect("request"),
        )
        .await
        .expect("infallible");
        read_only(false);
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("body");
        let refused: serde_json::Value = serde_json::from_slice(&bytes).expect("a json body");
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{refused}");
        let words = refused["error"].as_str().unwrap_or_default();
        assert!(words.contains("readonly"), "{refused}");
        assert_eq!(
            refused,
            serde_json::json!({ "error": words, "refusal": "other" }),
            "the setting's own refusal, with no search failure's cause"
        );
        assert!(
            !settings
                .board_search()
                .await
                .expect("read")
                .is_some_and(|s| s.embeddings),
            "a refused save writes nothing"
        );
    }

    /// Percent-encodes everything but unreserved characters, so an id or a
    /// path travels as one query value.
    fn urlencoding(raw: &str) -> String {
        raw.bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect()
    }

    /// `GET /kanban_board` serves the work-graph read with declared columns.
    #[tokio::test]
    async fn kanban_board_route_serves_declared_columns() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        settings
            .vocab_column_declare("triage", 1)
            .await
            .expect("col");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings, empty_work().await)
                .await
                .expect("state"),
        );
        let request = axum::http::Request::get("/kanban_board")
            .body(Body::empty())
            .expect("request");
        let response = oneshot(app, request).await.expect("infallible");
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("body");
        let board: KanbanBoard = serde_json::from_slice(&bytes).expect("board json");
        let names: Vec<&str> = board.columns.iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"triage"), "{names:?}");
    }

    /// `GET /board_columns` serves the board's own declared columns, in the
    /// board's order, with no card order.
    #[tokio::test]
    async fn board_columns_route_serves_the_boards_declared_columns() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        settings
            .vocab_column_declare("triage", 1)
            .await
            .expect("col");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings, empty_work().await)
                .await
                .expect("state"),
        );
        let read = |path: &'static str| {
            let app = app.clone();
            async move {
                let request = axum::http::Request::get(path)
                    .body(Body::empty())
                    .expect("request");
                let response = oneshot(app, request).await.expect("infallible");
                assert_eq!(response.status(), StatusCode::OK, "{path}");
                axum::body::to_bytes(response.into_body(), 64 * 1024)
                    .await
                    .expect("body")
            }
        };
        let board: KanbanBoard =
            serde_json::from_slice(&read("/kanban_board").await).expect("board json");
        let columns: Vec<crate::dto::KanbanColumn> =
            serde_json::from_slice(&read("/board_columns").await).expect("columns json");
        let names: Vec<&str> = columns.iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"triage"), "{names:?}");
        assert!(columns.iter().all(|c| c.order.is_empty()), "{columns:?}");
        let unordered: Vec<_> = board
            .columns
            .into_iter()
            .map(|c| crate::dto::KanbanColumn {
                order: Vec::new(),
                ..c
            })
            .collect();
        assert_eq!(columns, unordered);
    }

    /// `GET /kanban_board_mark` moves when a card is written and holds still
    /// otherwise; `GET /kanban_card` serves that card alone, an empty read for
    /// one not on the board, and a 400 for an id that is not a card's.
    #[tokio::test]
    async fn mark_and_card_routes_serve_the_change_signal_and_one_card() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        // Two handles on one work.db: the route's, and the writer's, as an
        // agent writes from its own process.
        let dir = tempfile::tempdir().expect("dir");
        let open = || async {
            WorkGraph::from_storage(Arc::new(
                SqliteStorage::open_local_as(
                    dir.path().join("work.db"),
                    hylla_storage_sqlite::StoreRole::Work,
                )
                .await
                .expect("work"),
            ))
            .await
            .expect("work schema")
        };
        let work = open().await;
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings, open().await)
                .await
                .expect("state"),
        );
        let get = |uri: String| {
            let app = app.clone();
            async move {
                let request = axum::http::Request::get(uri)
                    .body(Body::empty())
                    .expect("request");
                let response = oneshot(app, request).await.expect("infallible");
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
                    .await
                    .expect("body");
                (status, bytes)
            }
        };
        let mark = || async {
            let (status, bytes) = get("/kanban_board_mark".to_owned()).await;
            assert_eq!(status, StatusCode::OK);
            serde_json::from_slice::<crate::dto::KanbanBoardMark>(&bytes)
                .expect("mark json")
                .mark
        };
        let empty = mark().await;
        assert_eq!(mark().await, empty, "no write, same mark");
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("cols");
        let card = work
            .create_card(
                hylla_work::NewCard {
                    key: "k".into(),
                    author: hylla_work::Author::new("dev").expect("author"),
                    title: "Kept".into(),
                    column: "todo".into(),
                    body: "b".into(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .expect("card");
        assert_ne!(mark().await, empty, "a new card moves the mark");

        let id = card.id.as_str();
        let (status, bytes) = get(format!("/kanban_card?id={}", urlencode(id))).await;
        assert_eq!(status, StatusCode::OK);
        let read: crate::dto::KanbanCardRead = serde_json::from_slice(&bytes).expect("card json");
        assert_eq!(read.free_card.map(|c| c.title).as_deref(), Some("Kept"));
        let never = work
            .id_for(hylla_work::WorkNodeKind::Card, "never")
            .expect("id");
        let (status, bytes) = get(format!("/kanban_card?id={}", urlencode(never.as_str()))).await;
        assert_eq!(status, StatusCode::OK);
        let read: crate::dto::KanbanCardRead = serde_json::from_slice(&bytes).expect("card json");
        assert_eq!((read.card, read.free_card), (None, None));
        let comment = work
            .create(
                hylla_work::NewWorkNode {
                    kind: hylla_work::WorkNodeKind::Comment,
                    key: "c".into(),
                    author: hylla_work::Author::new("dev").expect("author"),
                    body: "remark".into(),
                    to: Vec::new(),
                },
                &[(hylla_work::WorkEdgeKind::On, card.id.clone())],
            )
            .await
            .expect("comment");
        let (status, _) = get(format!(
            "/kanban_card?id={}",
            urlencode(comment.id.as_str())
        ))
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    /// `GET /kanban_card_graph` carries the core's card graph as it is: the
    /// focus first, its parent, its sub-card, the card it links and the card
    /// it waits on, each edge with its kind; `null` for an id no card holds,
    /// and a 400 for the id of a node that is not a card.
    #[tokio::test]
    async fn card_graph_route_carries_the_core_read() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let work = empty_work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("cols");
        let cascade = {
            let mut c = hylla_config::Cascade::new();
            c.push(
                hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
                    .expect("limits"),
            );
            c
        };
        let limits = hylla_work::WorkLimits::resolve(&cascade).expect("limits");
        let new = |key: &str| hylla_work::NewCard {
            key: key.into(),
            author: hylla_work::Author::new("dev").expect("author"),
            title: key.into(),
            column: "todo".into(),
            body: "b".into(),
            to: Vec::new(),
        };
        let parent = work.create_card(new("parent"), &cols).await.expect("card");
        let linked = work.create_card(new("linked"), &cols).await.expect("card");
        let blocker = work.create_card(new("blocker"), &cols).await.expect("card");
        let focus = work
            .create_card_referencing(
                new("focus"),
                &cols,
                &limits,
                Vec::new(),
                std::slice::from_ref(&linked.id),
                Some(&parent.id),
            )
            .await
            .expect("focus");
        let queue = {
            let mut q = hylla_settings::shipped_board_queue().expect("queue");
            q.triggers.clear();
            q
        };
        let waiting = queue
            .states
            .iter()
            .find(|s| s.means == hylla_settings::QueueStateMeans::Waiting)
            .expect("a waiting state")
            .name
            .clone();
        let sight = hylla_work::Sight::new(hylla_work::Reader::Agent, Default::default());
        let names = hylla_settings::BoardNames::default();
        let columns = hylla_work::BoardColumns::new(["todo"], &std::collections::BTreeSet::new());
        let settled = hylla_settings::shipped_board_settled().expect("the seed");
        work.assignment_set(
            hylla_work::AssignmentSet {
                card: focus.id.clone(),
                duty: None,
                owner: Some("orch".to_owned()),
                assignee: Some("b-an1".to_owned()),
                rank: Some(1),
                state: waiting,
                blocked_by: vec![blocker.id.clone()],
                scope: "the scope".to_owned(),
                author: hylla_work::Author::new("orch").expect("author"),
            },
            None,
            hylla_work::QueueRules {
                queue: &queue,
                sight: &sight,
                names: &names,
                columns: &columns,
                settled: &settled,
            },
            &["b-an1".to_owned()],
            &limits,
        )
        .await
        .expect("assigned");
        let never = work
            .id_for(hylla_work::WorkNodeKind::Card, "never")
            .expect("id");
        let remark = work
            .create(
                hylla_work::NewWorkNode {
                    kind: hylla_work::WorkNodeKind::Comment,
                    key: "remark".into(),
                    author: hylla_work::Author::new("dev").expect("author"),
                    body: "a remark".into(),
                    to: Vec::new(),
                },
                &[(hylla_work::WorkEdgeKind::On, blocker.id.clone())],
            )
            .await
            .expect("comment");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(RouterState::new(api, settings, work).await.expect("state"));
        let get = |uri: String| {
            let app = app.clone();
            async move {
                let request = axum::http::Request::get(uri)
                    .body(Body::empty())
                    .expect("request");
                let response = oneshot(app, request).await.expect("infallible");
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
                    .await
                    .expect("body");
                (status, bytes)
            }
        };

        let (status, bytes) = get(format!(
            "/kanban_card_graph?id={}",
            query_value(focus.id.as_str())
        ))
        .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{}",
            String::from_utf8_lossy(&bytes)
        );
        let graph: Option<crate::dto::KanbanCardGraph> =
            serde_json::from_slice(&bytes).expect("graph json");
        let graph = graph.expect("the focus is a card the person sees");
        let keys: Vec<&str> = graph.cards.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys.first(), Some(&"focus"), "the focus comes first");
        let mut around: Vec<&str> = keys[1..].to_vec();
        around.sort_unstable();
        assert_eq!(around, ["blocker", "linked", "parent"]);
        let key_of = |id: &str| {
            graph
                .cards
                .iter()
                .find(|c| c.id == id)
                .map(|c| c.key.clone())
                .expect("an edge joins shown cards")
        };
        let mut edges: Vec<(String, String, crate::dto::KanbanCardEdgeKind)> = graph
            .edges
            .iter()
            .map(|e| (key_of(&e.from), key_of(&e.to), e.kind))
            .collect();
        edges.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        use crate::dto::KanbanCardEdgeKind as K;
        assert_eq!(
            edges,
            [
                ("focus".to_owned(), "blocker".to_owned(), K::Wait),
                ("focus".to_owned(), "linked".to_owned(), K::Link),
                ("focus".to_owned(), "parent".to_owned(), K::Parent),
            ]
        );
        assert_eq!(
            graph.waits_on_focus,
            crate::dto::KanbanWaitsOnFocus::NotRead
        );
        assert_eq!(
            graph.left_out,
            crate::dto::KanbanCardGraphLeftOut::default()
        );
        let wire: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(wire["waits_on_focus"], "not_read");
        assert!(
            wire["edges"]
                .as_array()
                .expect("edges")
                .iter()
                .any(|e| e["kind"] == "wait" && e.get("entry").is_none()),
            "{wire}"
        );

        let (status, bytes) = get(format!(
            "/kanban_card_graph?id={}",
            query_value(never.as_str())
        ))
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(&bytes[..], b"null", "no card holds the id");
        // As `/kanban_card` answers: an id that names no node holds no card,
        // and the id of a node that is not a card is a 400.
        let (status, bytes) = get("/kanban_card_graph?id=not%20a%20card".to_owned()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(&bytes[..], b"null", "an id that names no node");
        let (status, bytes) = get(format!(
            "/kanban_card_graph?id={}",
            query_value(remark.id.as_str())
        ))
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "a comment is no card: {}",
            String::from_utf8_lossy(&bytes)
        );
    }

    /// `GET /kanban_board_graph` carries the core's board graph as it is:
    /// every card the person sees and the edges between them, an archived card
    /// and the tie into it counted as left out unless archived cards are asked
    /// for, and drawn when they are.
    #[tokio::test]
    async fn board_graph_route_carries_the_core_read() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let work = empty_work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("cols");
        let cascade = {
            let mut c = hylla_config::Cascade::new();
            c.push(
                hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
                    .expect("limits"),
            );
            c
        };
        let limits = hylla_work::WorkLimits::resolve(&cascade).expect("limits");
        let new = |key: &str| hylla_work::NewCard {
            key: key.into(),
            author: hylla_work::Author::new("dev").expect("author"),
            title: key.into(),
            column: "todo".into(),
            body: "b".into(),
            to: Vec::new(),
        };
        let parent = work.create_card(new("parent"), &cols).await.expect("card");
        let old = work.create_card(new("old"), &cols).await.expect("card");
        work.create_card_referencing(
            new("child"),
            &cols,
            &limits,
            Vec::new(),
            std::slice::from_ref(&old.id),
            Some(&parent.id),
        )
        .await
        .expect("child");
        work.archive_card(&old, hylla_work::Author::new("dev").expect("author"))
            .await
            .expect("archived");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(RouterState::new(api, settings, work).await.expect("state"));
        let get = |uri: &str| {
            let app = app.clone();
            let uri = uri.to_owned();
            async move {
                let request = axum::http::Request::get(uri)
                    .body(Body::empty())
                    .expect("request");
                let response = oneshot(app, request).await.expect("infallible");
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
                    .await
                    .expect("body");
                (status, bytes)
            }
        };
        use crate::dto::KanbanCardEdgeKind as K;
        struct Case {
            name: &'static str,
            uri: &'static str,
            want_cards: &'static [&'static str],
            want_edges: &'static [(&'static str, &'static str, K)],
            left_out: (usize, usize),
        }
        let cases = [
            Case {
                name: "archived cards left out by default",
                uri: "/kanban_board_graph",
                want_cards: &["child", "parent"],
                want_edges: &[("child", "parent", K::Parent)],
                left_out: (1, 1),
            },
            Case {
                name: "archived cards left out when not asked",
                uri: "/kanban_board_graph?include_archived=false",
                want_cards: &["child", "parent"],
                want_edges: &[("child", "parent", K::Parent)],
                left_out: (1, 1),
            },
            Case {
                name: "archived cards taken in when asked",
                uri: "/kanban_board_graph?include_archived=true",
                want_cards: &["child", "old", "parent"],
                want_edges: &[("child", "old", K::Link), ("child", "parent", K::Parent)],
                left_out: (0, 0),
            },
        ];
        for Case {
            name,
            uri,
            want_cards,
            want_edges,
            left_out: (archived, ties),
        } in cases
        {
            let (status, bytes) = get(uri).await;
            assert_eq!(
                status,
                StatusCode::OK,
                "{name}: {}",
                String::from_utf8_lossy(&bytes)
            );
            let graph: crate::dto::KanbanBoardGraph =
                serde_json::from_slice(&bytes).expect("graph json");
            let mut keys: Vec<&str> = graph.cards.iter().map(|c| c.key.as_str()).collect();
            keys.sort_unstable();
            assert_eq!(keys, want_cards, "{name}");
            let key_of = |id: &str| {
                graph
                    .cards
                    .iter()
                    .find(|c| c.id == id)
                    .map(|c| c.key.as_str())
                    .expect("an edge joins shown cards")
            };
            let mut edges: Vec<(&str, &str, K)> = graph
                .edges
                .iter()
                .map(|e| (key_of(&e.from), key_of(&e.to), e.kind))
                .collect();
            edges.sort_unstable_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
            assert_eq!(edges, want_edges, "{name}");
            assert_eq!(
                graph.left_out,
                crate::dto::KanbanCardGraphLeftOut {
                    archived,
                    ties,
                    ..Default::default()
                },
                "{name}"
            );
            let wire: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
            assert_eq!(
                (&wire["left_out"]["archived"], &wire["left_out"]["ties"]),
                (&serde_json::json!(archived), &serde_json::json!(ties)),
                "{name}: the counts cross under the core's names"
            );
        }
    }

    /// The lazy board's routes: the light list then only changes, the Archived
    /// lane paged by the declared size, and the declaration itself.
    #[tokio::test]
    async fn since_archived_and_sync_routes_serve_the_lazy_board() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        settings
            .vocab_column_declare("todo", 1000)
            .await
            .expect("col");
        let dir = tempfile::tempdir().expect("dir");
        let open = || async {
            WorkGraph::from_storage(Arc::new(
                SqliteStorage::open_local_as(
                    dir.path().join("work.db"),
                    hylla_storage_sqlite::StoreRole::Work,
                )
                .await
                .expect("work"),
            ))
            .await
            .expect("work schema")
        };
        let work = open().await;
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings.clone(), open().await)
                .await
                .expect("state"),
        );
        let call = |uri: &'static str, body: Option<serde_json::Value>| {
            let app = app.clone();
            async move {
                let request = match body {
                    Some(body) => axum::http::Request::post(uri)
                        .header("content-type", "application/json")
                        .body(Body::from(body.to_string())),
                    None => axum::http::Request::get(uri).body(Body::empty()),
                }
                .expect("request");
                let response = oneshot(app, request).await.expect("infallible");
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
                    .await
                    .expect("body");
                (
                    status,
                    serde_json::from_slice::<serde_json::Value>(&bytes).ok(),
                )
            }
        };
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("cols");
        let new = |key: &str| hylla_work::NewCard {
            key: key.into(),
            author: hylla_work::Author::new("dev").expect("author"),
            title: key.into(),
            column: "todo".into(),
            body: "b".into(),
            to: Vec::new(),
        };
        work.create_card(new("one"), &cols).await.expect("card");

        let (status, first) =
            call("/kanban_board_since", Some(serde_json::json!({"since": 0}))).await;
        assert_eq!(status, StatusCode::OK);
        let first = first.expect("json");
        assert_eq!(first["free_cards"].as_array().map(Vec::len), Some(1));
        work.create_card(new("two"), &cols).await.expect("card");
        let (_, next) = call(
            "/kanban_board_since",
            Some(serde_json::json!({
                "since": first["at"],
                "store_id": first["store_id"],
                "held": first["held"],
            })),
        )
        .await;
        let next = next.expect("json");
        let titles: Vec<&str> = next["free_cards"]
            .as_array()
            .expect("cards")
            .iter()
            .filter_map(|c| c["title"].as_str())
            .collect();
        assert_eq!((titles, next["columns"].is_null()), (vec!["two"], true));

        let (status, _) = call("/board_sync_settings", None).await;
        assert_eq!(
            status,
            StatusCode::INTERNAL_SERVER_ERROR,
            "undeclared refuses"
        );
        settings.seed_default_board_sync().await.expect("seed");
        let (status, decl) = call("/board_sync_settings", None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(decl.expect("json")["mark_poll_ms"].as_u64().is_some());
        let (status, page) = call("/kanban_archived", Some(serde_json::json!({}))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(page.expect("json")["total"], 0);
    }

    fn urlencode(s: &str) -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    (b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect()
    }

    /// `POST /card_delete` deletes a board card, answers 404 for one already gone and 409 for
    /// one something else still points at or whose thread changed since it was shown.
    #[tokio::test]
    async fn card_delete_route_deletes_and_refuses_by_status() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let work = empty_work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("cols");
        let new = |key: &str| hylla_work::NewCard {
            key: key.into(),
            author: hylla_work::Author::new("dev").expect("author"),
            title: key.into(),
            column: "todo".into(),
            body: "b".into(),
            to: Vec::new(),
        };
        let gone = work.create_card(new("gone"), &cols).await.expect("card");
        let parent = work.create_card(new("parent"), &cols).await.expect("card");
        let limits = hylla_work::WorkLimits::resolve(&{
            let mut c = hylla_config::Cascade::new();
            c.push(
                hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
                    .expect("limits"),
            );
            c
        })
        .expect("limits");
        work.create_card_referencing(
            new("child"),
            &cols,
            &limits,
            Vec::new(),
            &[],
            Some(&parent.id),
        )
        .await
        .expect("child");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let remark = work
            .create(
                hylla_work::NewWorkNode {
                    kind: hylla_work::WorkNodeKind::Comment,
                    key: "late".into(),
                    author: hylla_work::Author::new("dev").expect("author"),
                    body: "added after the panel opened".into(),
                    to: Vec::new(),
                },
                &[(hylla_work::WorkEdgeKind::On, gone.id.clone())],
            )
            .await
            .expect("comment");
        let app = router(RouterState::new(api, settings, work).await.expect("state"));
        let delete = |card: &hylla_work::WorkNode, thread: &[&str]| {
            let request = axum::http::Request::post("/card_delete")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "card_id": card.id.as_str(),
                        "card_version": card.uuid.to_string(),
                        "thread": thread,
                    })
                    .to_string(),
                ))
                .expect("request");
            oneshot(app.clone(), request)
        };

        // The person was shown no comment, so the one added since holds the card.
        let unseen = delete(&gone, &[]).await.expect("infallible");
        assert_eq!(unseen.status(), StatusCode::CONFLICT);
        let response = delete(&gone, &[remark.id.as_str()])
            .await
            .expect("infallible");
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("body");
        let outcome: CardDeleteOutcome = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(outcome.card_id, gone.id.as_str());
        assert_eq!(outcome.nodes_closed, 2);

        let again = delete(&gone, &[]).await.expect("infallible");
        assert_eq!(again.status(), StatusCode::NOT_FOUND);
        let held = delete(&parent, &[]).await.expect("infallible");
        assert_eq!(held.status(), StatusCode::CONFLICT);
    }

    /// `/card_move` and `/card_archive` write as the host's person and refuse
    /// by status; a host that names nobody answers 501 and writes nothing.
    #[tokio::test]
    async fn card_move_and_archive_routes_write_as_the_hosts_person() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        settings.vocab_column_declare("todo", 1000).await.unwrap();
        settings.vocab_column_declare("done", 1010).await.unwrap();
        let work = empty_work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo", "done"]).expect("cols");
        let card = work
            .create_card(
                hylla_work::NewCard {
                    key: "k".into(),
                    author: hylla_work::Author::new("agent").expect("author"),
                    title: "k".into(),
                    column: "todo".into(),
                    body: "b".into(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .expect("card");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        // The move is written as the host's person; that the author lands is
        // the work-board suite's to prove, since this router owns the graph.
        let nobody = router(
            RouterState::new(api.clone(), settings.clone(), empty_work().await)
                .await
                .expect("state"),
        );
        let hosted = router(
            RouterState::new(api, settings, work)
                .await
                .expect("state")
                .with_board_person(hylla_work::Author::new("evan").expect("person")),
        );
        let post = |app: &Router, path: &str, body: serde_json::Value| {
            let request = axum::http::Request::post(path)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .expect("request");
            oneshot(app.clone(), request)
        };
        let outcome = |response: Response| async move {
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
                .await
                .expect("body");
            (
                status,
                serde_json::from_slice::<CardChangeOutcome>(&bytes).ok(),
            )
        };
        let version = card.uuid.to_string();
        let to_done = serde_json::json!({
            "card_id": card.id.as_str(), "card_version": version, "column": "done",
        });

        let archive = serde_json::json!({ "card_id": card.id.as_str(), "card_version": version });
        for (path, body) in [("/card_move", &to_done), ("/card_archive", &archive)] {
            let unhosted = post(&nobody, path, body.clone()).await.expect("infallible");
            assert_eq!(unhosted.status(), StatusCode::NOT_IMPLEMENTED, "{path}");
        }

        let (status, moved) = outcome(
            post(&hosted, "/card_move", to_done.clone())
                .await
                .expect("infallible"),
        )
        .await;
        let moved = moved.expect("an outcome");
        assert_eq!((status, moved.column.as_str()), (StatusCode::OK, "done"));

        let stale = post(&hosted, "/card_move", to_done)
            .await
            .expect("infallible");
        assert_eq!(stale.status(), StatusCode::CONFLICT);
        let nowhere = post(
            &hosted,
            "/card_move",
            serde_json::json!({
                "card_id": card.id.as_str(), "card_version": moved.version, "column": "x",
            }),
        )
        .await
        .expect("infallible");
        assert_eq!(nowhere.status(), StatusCode::BAD_REQUEST);

        let (status, archived) = outcome(
            post(
                &hosted,
                "/card_archive",
                serde_json::json!({ "card_id": card.id.as_str(), "card_version": moved.version }),
            )
            .await
            .expect("infallible"),
        )
        .await;
        assert_eq!(
            (status, archived.map(|a| a.archived)),
            (StatusCode::OK, Some(true))
        );
        let unknown = post(
            &hosted,
            "/card_archive",
            serde_json::json!({ "card_id": "hylla.work@main/card/none", "card_version": "v" }),
        )
        .await
        .expect("infallible");
        assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn card_move_wire_reports_actor_and_change_without_losing_card_fields() {
        let settings = SettingsDb::open_in_memory().await.unwrap();
        settings.seed_default_harness_profiles().await.unwrap();
        settings.vocab_column_declare("todo", 1000).await.unwrap();
        settings.vocab_column_declare("done", 1010).await.unwrap();
        let store = Arc::new(
            SqliteStorage::open_in_memory_as(hylla_storage_sqlite::StoreRole::Work)
                .await
                .unwrap(),
        );
        let work = WorkGraph::from_storage(store.clone()).await.unwrap();
        let cols = hylla_work::DeclaredColumns::new(["todo", "done"]).unwrap();
        let card = work
            .create_card(
                hylla_work::NewCard {
                    key: "move-wire".into(),
                    author: hylla_work::Author::new("creator").unwrap(),
                    title: "Keep this title".into(),
                    column: "todo".into(),
                    body: "Keep this body".into(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .unwrap();
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.unwrap(),
        )));
        for column in ["todo", "done"] {
            work.create_card(
                hylla_work::NewCard {
                    key: format!("peer-{column}"),
                    author: hylla_work::Author::new("creator").unwrap(),
                    title: format!("Peer in {column}"),
                    column: column.into(),
                    body: String::new(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .unwrap();
        }
        let mut version = card.uuid.to_string();
        // Each request uses a different actor from the card's latest writer.
        // A no-op must report the requester, not that writer.
        for (actor, column, position, expected_change) in [
            ("evan", "done", None, true),
            ("planner", "done", None, false),
            ("evan", "done", Some(1), true),
            ("planner", "todo", None, true),
            ("evan", "todo", None, false),
            ("planner", "todo", Some(1), true),
        ] {
            let app = router(
                RouterState::new(
                    api.clone(),
                    settings.clone(),
                    WorkGraph::from_storage(store.clone()).await.unwrap(),
                )
                .await
                .unwrap()
                .with_board_person(hylla_work::Author::new(actor).unwrap()),
            );
            let request = axum::http::Request::post("/card_move")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "card_id": card.id.as_str(), "card_version": version,
                        "column": column, "position": position,
                    })
                    .to_string(),
                ))
                .unwrap();
            let response = oneshot(app, request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
                .await
                .unwrap();
            let wire: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(wire["actor"], actor, "{column} at {position:?}");
            assert_eq!(
                wire["changed"], expected_change,
                "{actor}: {column} at {position:?}"
            );
            let typed: CardMoveOutcome = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(typed.actor, actor);
            assert_eq!(typed.changed, expected_change);
            assert_eq!(serde_json::to_value(&typed).unwrap(), wire);
            let mut fields: Vec<_> = wire
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            fields.sort_unstable();
            assert_eq!(
                fields,
                [
                    "actor", "archived", "card_id", "changed", "colour", "column", "kind",
                    "pinned", "title", "version"
                ]
            );
            // Older clients still read every field at the top level.
            let legacy: CardChangeOutcome = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(legacy.card_id, card.id.as_str());
            assert_eq!(legacy.column, column);
            assert!(!legacy.archived);
            assert!(!legacy.pinned);
            assert_eq!(legacy.title.as_deref(), Some("Keep this title"));
            assert!(legacy.kind.is_none());
            assert!(legacy.colour.is_none());
            if !expected_change {
                assert_eq!(legacy.version, version);
            } else if position.is_none() {
                assert_ne!(legacy.version, version);
            }
            let stored = work.node(&card.id).await.unwrap();
            assert_eq!(stored.uuid.to_string(), legacy.version);
            assert_eq!(stored.column.as_deref(), Some(column));
            if expected_change && position.is_none() {
                assert_eq!(stored.author.as_str(), actor);
            }
            if let Some(position) = position {
                let head = work.head().await.unwrap();
                let created = work
                    .first_versions(hylla_work::WorkNodeKind::Card)
                    .await
                    .unwrap();
                let order = head.board_order(&created).unwrap();
                assert_eq!(order.columns[column][position], card.id);
            }
            version = legacy.version;
        }
        let app = router(
            RouterState::new(api, settings, work)
                .await
                .unwrap()
                .with_board_person(hylla_work::Author::new("evan").unwrap()),
        );
        let request = axum::http::Request::post("/card_archive")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::json!({
                    "card_id": card.id.as_str(), "card_version": version,
                })
                .to_string(),
            ))
            .unwrap();
        let response = oneshot(app, request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        let archive: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(archive["archived"], true);
        assert!(archive.get("actor").is_none());
        assert!(archive.get("changed").is_none());
    }

    /// A column a removal marked and did not finish answers a card created or
    /// moved into it 409 with its own words: the column by name, that a
    /// removal is running or was interrupted, and how to finish it; never
    /// "not a column on this board", which it still is. Removing it again
    /// over the same route finishes it.
    #[tokio::test]
    async fn a_column_a_removal_marked_answers_its_own_conflict() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        settings
            .seed_default_board_recipients()
            .await
            .expect("recipients");
        settings
            .board_column_add("spare", Some("Spare"))
            .await
            .expect("add spare");
        let to = hylla_settings::shipped_board_recipients()
            .expect("shipped recipients")
            .default;
        let store = Arc::new(
            SqliteStorage::open_in_memory_as(hylla_storage_sqlite::StoreRole::Work)
                .await
                .expect("work"),
        );
        let work = WorkGraph::from_storage(store.clone())
            .await
            .expect("work schema");
        let columns = hylla_work::board_columns(&settings).await.expect("columns");
        let mover = work
            .create_card(
                hylla_work::NewCard {
                    key: "mover".into(),
                    author: hylla_work::Author::new("agent").expect("author"),
                    title: "The mover".into(),
                    column: "backlog".into(),
                    body: "b".into(),
                    to: Vec::new(),
                },
                &columns.declared().expect("declared"),
            )
            .await
            .expect("card");
        // A removal that marked the column and stopped there.
        work.mark_column_removal(
            "spare",
            &columns.get("spare").expect("spare").uuid,
            &hylla_work::Author::new("developer").expect("author"),
        )
        .await
        .expect("mark");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(
                api,
                settings.clone(),
                WorkGraph::from_storage(store).await.expect("work schema"),
            )
            .await
            .expect("state")
            .with_board_person(hylla_work::Author::new("developer").expect("person")),
        );
        let call = |path: &str, body: serde_json::Value| {
            let request = axum::http::Request::post(path)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .expect("request");
            let app = app.clone();
            async move {
                let response = oneshot(app, request).await.expect("infallible");
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
                    .await
                    .expect("body");
                (
                    status,
                    serde_json::from_slice::<serde_json::Value>(&bytes)
                        .unwrap_or(serde_json::Value::Null),
                )
            }
        };
        let moved = call(
            "/card_move",
            serde_json::json!({
                "card_id": mover.id.as_str(), "card_version": mover.uuid.to_string(),
                "column": "spare",
            }),
        )
        .await;
        let created = call(
            "/card_create",
            serde_json::json!({
                "key": "arrival", "title": "The arrival", "column": "spare", "to": to,
            }),
        )
        .await;
        for (what, (status, body)) in [("move", moved), ("create", created)] {
            assert_eq!(status, StatusCode::CONFLICT, "{what}: {body}");
            let words = body["error"].as_str().expect("typed body");
            for part in [
                "spare",
                "being removed",
                "interrupted",
                "remove the column again",
            ] {
                assert!(
                    words.to_lowercase().contains(part),
                    "{what}: {part:?} in {words}"
                );
            }
        }
        assert!(
            !hylla_work::board_order(&work)
                .await
                .expect("order")
                .columns
                .contains_key("spare"),
            "nothing landed in the column"
        );
        let (status, body) = call(
            "/board_column",
            serde_json::json!({"op": "remove", "name": "spare"}),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "removing it again finishes it: {body}"
        );
        assert!(
            hylla_work::board_columns(&settings)
                .await
                .expect("columns")
                .get("spare")
                .is_err(),
            "the column is gone"
        );
    }

    /// The nesting routes over real stores: the person
    /// puts a card under another and takes it out, each time only the parent
    /// link changing; a card under itself, a loop, a stale version and a
    /// parent gone are 4xx refusals in the person's words that change
    /// nothing; and the sub-card view switch is read back on the board.
    #[tokio::test]
    async fn nesting_routes_reparent_and_switch_the_sub_card_view() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let work = empty_work().await;
        let cols = hylla_work::board_columns(&settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        let mut made = Vec::new();
        for (key, column) in [("p", "backlog"), ("c", "ready")] {
            made.push(
                work.create_card(
                    hylla_work::NewCard {
                        key: key.into(),
                        author: hylla_work::Author::new("agent").expect("author"),
                        title: key.into(),
                        column: column.into(),
                        body: "b".into(),
                        to: Vec::new(),
                    },
                    &cols,
                )
                .await
                .expect("card"),
            );
        }
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let state = RouterState::new(api, settings.clone(), work)
            .await
            .expect("state")
            .with_board_person(hylla_work::Author::new("developer").expect("person"));
        let app = router(state);
        let send = |path: &str, body: Option<serde_json::Value>| {
            let request = match body {
                Some(body) => axum::http::Request::post(path)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body.to_string())),
                None => axum::http::Request::get(path).body(Body::empty()),
            }
            .expect("request");
            let app = app.clone();
            async move {
                let response = oneshot(app, request).await.expect("infallible");
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
                    .await
                    .expect("body");
                (
                    status,
                    serde_json::from_slice::<serde_json::Value>(&bytes)
                        .unwrap_or_else(|_| serde_json::json!(String::from_utf8_lossy(&bytes))),
                )
            }
        };
        let (p, c) = (made[0].clone(), made[1].clone());
        let id = |card: &hylla_work::WorkNode| card.id.as_str().to_owned();
        let free = |board: &serde_json::Value, card: &str| {
            board["free_cards"]
                .as_array()
                .expect("cards")
                .iter()
                .find(|x| x["id"] == serde_json::json!(card))
                .expect("listed")
                .clone()
        };

        let (status, board) = send("/kanban_board", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(board["sub_cards_separate"], serde_json::json!(false));
        assert!(
            free(&board, &id(&c)).get("parent").is_none(),
            "a card under none carries no parent"
        );

        let (status, attached) = send(
            "/card_reparent",
            Some(serde_json::json!({
                "card_id": id(&c), "card_version": c.uuid.to_string(), "parent_id": id(&p),
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{attached}");
        assert_eq!(attached["column"], serde_json::json!("ready"));
        let (_, board) = send("/kanban_board", None).await;
        let child = free(&board, &id(&c));
        assert_eq!(child["parent"], serde_json::json!(id(&p)));
        assert_eq!(child["column"], serde_json::json!("ready"));
        assert_eq!(
            child["comments"],
            serde_json::json!([]),
            "no line in the thread"
        );
        let line = child["history"]
            .as_array()
            .expect("history")
            .last()
            .expect("line")
            .clone();
        assert_eq!(line["change"]["action"], serde_json::json!("reparented"));
        assert_eq!(line["author"], serde_json::json!("developer"));
        // The person sees every card: the line names the parent by its title,
        // read when the board is read.
        assert_eq!(
            line["body"],
            serde_json::json!(format!(
                "Put under “{}”.",
                p.title.as_deref().expect("title")
            ))
        );

        // Refusals: a loop, a card under itself, a stale version, a parent gone.
        let p_now = free(&board, &id(&p));
        let gone = format!("{}x", id(&p));
        for (body, expect, words) in [
            (
                serde_json::json!({"card_id": id(&p), "card_version": p_now["version"], "parent_id": id(&c)}),
                StatusCode::BAD_REQUEST,
                "would make a loop",
            ),
            (
                serde_json::json!({"card_id": id(&p), "card_version": p_now["version"], "parent_id": id(&p)}),
                StatusCode::BAD_REQUEST,
                "cannot go under itself",
            ),
            (
                serde_json::json!({"card_id": id(&c), "card_version": c.uuid.to_string()}),
                StatusCode::CONFLICT,
                "reload and try again",
            ),
            (
                serde_json::json!({"card_id": id(&p), "card_version": p_now["version"], "parent_id": gone}),
                StatusCode::BAD_REQUEST,
                "not on the board",
            ),
        ] {
            let (status, answer) = send("/card_reparent", Some(body.clone())).await;
            assert_eq!(status, expect, "{body}: {answer}");
            assert!(answer.to_string().contains(words), "{body}: {answer}");
        }
        let (_, board) = send("/kanban_board", None).await;
        assert!(free(&board, &id(&p)).get("parent").is_none());
        assert_eq!(free(&board, &id(&p))["version"], p_now["version"]);

        let (status, detached) = send(
            "/card_reparent",
            Some(serde_json::json!({"card_id": id(&c), "card_version": attached["version"]})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{detached}");
        let (_, board) = send("/kanban_board", None).await;
        assert!(free(&board, &id(&c)).get("parent").is_none());

        let (status, view) = send(
            "/board_sub_cards",
            Some(serde_json::json!({"separate": true})),
        )
        .await;
        assert_eq!(
            (status, &view["separate"]),
            (StatusCode::OK, &serde_json::json!(true))
        );
        let (_, board) = send("/kanban_board", None).await;
        assert_eq!(board["sub_cards_separate"], serde_json::json!(true));
        let (status, _) = send(
            "/board_sub_cards",
            Some(serde_json::json!({"separate": true, "extra": 1})),
        )
        .await;
        assert!(status.is_client_error(), "unknown fields are refused");
    }

    /// The board-control routes over real stores: place, pin, edit (sized by
    /// the host's declarations), style, restore and history on a card; add,
    /// rename, hide and remove a column; the Archived lane; colours and kinds.
    /// Each refusal is a 4xx naming what the board declares, and the board
    /// read shows every change.
    #[tokio::test]
    async fn board_control_routes_change_the_board_and_the_read_shows_it() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let work = empty_work().await;
        let cols = hylla_work::board_columns(&settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        let mut made = Vec::new();
        // The person made B, so the person may change its words.
        for (key, maker) in [("a", "agent"), ("b", "developer")] {
            made.push(
                work.create_card(
                    hylla_work::NewCard {
                        key: key.into(),
                        author: hylla_work::Author::new(maker).expect("author"),
                        title: key.into(),
                        column: "backlog".into(),
                        body: "b".into(),
                        to: Vec::new(),
                    },
                    &cols,
                )
                .await
                .expect("card"),
            );
        }
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("limits"),
        );
        let state = RouterState::new(api, settings.clone(), work)
            .await
            .expect("state")
            .with_board_person(hylla_work::Author::new("developer").expect("person"));
        let no_limits = router(state.clone());
        let app = router(state.with_board_cascade(cascade));
        let send = |app: &Router, path: &str, body: Option<serde_json::Value>| {
            let request = match body {
                Some(body) => axum::http::Request::post(path)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body.to_string())),
                None => axum::http::Request::get(path).body(Body::empty()),
            }
            .expect("request");
            let app = app.clone();
            async move {
                let response = oneshot(app, request).await.expect("infallible");
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
                    .await
                    .expect("body");
                (
                    status,
                    serde_json::from_slice::<serde_json::Value>(&bytes)
                        .unwrap_or(serde_json::Value::Null),
                )
            }
        };
        let (a, b) = (made[0].clone(), made[1].clone());
        let id = |card: &hylla_work::WorkNode| card.id.as_str().to_owned();

        let (status, placed) = send(
            &app,
            "/card_move",
            Some(serde_json::json!({
                "card_id": id(&a), "card_version": a.uuid.to_string(),
                "column": "backlog", "position": 1,
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{placed}");
        let (status, pinned) = send(
            &app,
            "/card_pin",
            Some(serde_json::json!({
                "card_id": id(&b), "card_version": b.uuid.to_string(), "pinned": true,
            })),
        )
        .await;
        assert_eq!(
            (status, &pinned["pinned"]),
            (StatusCode::OK, &serde_json::json!(true))
        );
        let edit = serde_json::json!({
            "card_id": id(&b), "card_version": pinned["version"], "title": "B, sharper",
        });
        let (status, _) = send(&no_limits, "/card_edit", Some(edit.clone())).await;
        assert_eq!(status, StatusCode::NOT_IMPLEMENTED, "no limits declared");
        let (status, edited) = send(&app, "/card_edit", Some(edit)).await;
        assert_eq!(
            (status, &edited["title"]),
            (StatusCode::OK, &serde_json::json!("B, sharper"))
        );
        let (status, refused) = send(
            &app,
            "/card_style",
            Some(serde_json::json!({
                "card_id": id(&b), "card_version": edited["version"], "kind": "bug",
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert!(
            refused.to_string().contains("Question (question)"),
            "{refused}"
        );
        let (status, styled) = send(
            &app,
            "/card_style",
            Some(serde_json::json!({
                "card_id": id(&b), "card_version": edited["version"],
                "kind": "note", "colour": "teal",
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{styled}");
        let (status, history) =
            send(&app, &format!("/card_history?card_id={}", id(&b)), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            history[0]["title"],
            serde_json::json!("b"),
            "the first title stays"
        );

        let (status, archived) = send(
            &app,
            "/card_archive",
            Some(serde_json::json!({ "card_id": id(&a), "card_version": placed["version"] })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, restored) = send(
            &app,
            "/card_restore",
            Some(serde_json::json!({ "card_id": id(&a), "card_version": archived["version"] })),
        )
        .await;
        assert_eq!(
            (status, &restored["archived"]),
            (StatusCode::OK, &serde_json::json!(false))
        );

        for (body, expect) in [
            (
                serde_json::json!({"op": "add", "name": "review", "label": "In review"}),
                StatusCode::OK,
            ),
            (
                serde_json::json!({"op": "rename", "name": "review", "label": "Checking"}),
                StatusCode::OK,
            ),
            (
                serde_json::json!({"op": "hide", "name": "review", "hidden": true}),
                StatusCode::OK,
            ),
            (
                serde_json::json!({"op": "rename", "name": "nowhere"}),
                StatusCode::BAD_REQUEST,
            ),
            (
                serde_json::json!({"op": "remove", "name": "backlog"}),
                StatusCode::CONFLICT,
            ),
        ] {
            let (status, answer) = send(&app, "/board_column", Some(body.clone())).await;
            assert_eq!(status, expect, "{body}: {answer}");
        }
        let (status, _) = send(
            &app,
            "/board_archived_lane",
            Some(serde_json::json!({"shown": true})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        for body in [
            serde_json::json!({"op": "add_colour", "name": "mint"}),
            serde_json::json!({"op": "set_kind", "name": "idea", "colour": "mint"}),
        ] {
            let (status, answer) = send(&app, "/board_tag", Some(body.clone())).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{body}: {answer}");
        }
        let (status, in_use) = send(
            &app,
            "/board_tag",
            Some(serde_json::json!({"op": "remove_colour", "name": "mint"})),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{in_use}");

        let (status, board) = send(&app, "/kanban_board", None).await;
        assert_eq!(status, StatusCode::OK);
        let column = |name: &str| {
            board["columns"]
                .as_array()
                .expect("columns")
                .iter()
                .find(|c| c["name"] == serde_json::json!(name))
                .expect("declared")
                .clone()
        };
        assert_eq!(column("review")["hidden"], serde_json::json!(true));
        assert_eq!(column("review")["label"], serde_json::json!("Checking"));
        assert_eq!(
            column("backlog")["order"],
            serde_json::json!([id(&b), id(&a)]),
            "pinned b on top"
        );
        assert_eq!(board["archived_lane_shown"], serde_json::json!(true));
        assert!(
            board["card_kinds"]
                .as_array()
                .is_some_and(|k| k.iter().any(|k| k["name"] == serde_json::json!("idea")))
        );
        let shown_b = board["free_cards"]
            .as_array()
            .expect("cards")
            .iter()
            .find(|c| c["id"] == serde_json::json!(id(&b)))
            .expect("b")
            .clone();
        assert_eq!(
            (
                &shown_b["pinned"],
                &shown_b["kind"],
                &shown_b["colour"],
                &shown_b["position"]
            ),
            (
                &serde_json::json!(true),
                &serde_json::json!("note"),
                &serde_json::json!("teal"),
                &serde_json::json!(0)
            )
        );
        assert_eq!(
            shown_b["comments"],
            serde_json::json!([]),
            "no line in the thread"
        );
        let kinds: Vec<&serde_json::Value> = shown_b["history"]
            .as_array()
            .expect("history")
            .iter()
            .map(|c| &c["change"]["action"])
            .collect();
        assert_eq!(
            kinds,
            [
                &serde_json::json!("pinned"),
                &serde_json::json!("edited"),
                &serde_json::json!("styled")
            ]
        );
    }

    /// `/card_create` and `/card_comment` write as the host's person, with the
    /// files they carry tied to what they made; each refusal is a 4xx in the
    /// person's words; a host that names nobody answers 501 and writes nothing.
    #[tokio::test]
    async fn card_create_and_comment_routes_write_as_the_hosts_person() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        settings
            .seed_default_attachment_limits()
            .await
            .expect("limits");
        settings.vocab_column_declare("todo", 1000).await.unwrap();
        settings
            .seed_default_board_recipients()
            .await
            .expect("recipients");
        let to = hylla_settings::shipped_board_recipients()
            .expect("shipped recipients")
            .default;
        let root = tempfile::tempdir().expect("root");
        let open = std::fs::canonicalize(root.path()).expect("real");
        let shot = open.join("shot.png");
        std::fs::write(&shot, b"\x89PNG\r\n\x1a\nroute").expect("png");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let folders =
            || crate::attachment_save::OpenFolders::new([open.clone()]).expect("open folders");
        let nobody = router(
            RouterState::new(api.clone(), settings.clone(), empty_work().await)
                .await
                .expect("state")
                .with_open_folders(folders()),
        );
        // Two handles on one store: the router owns its graph, the test reads
        // what the routes wrote through the other.
        let store = Arc::new(
            SqliteStorage::open_in_memory_as(hylla_storage_sqlite::StoreRole::Work)
                .await
                .expect("work"),
        );
        let work = WorkGraph::from_storage(store.clone())
            .await
            .expect("work schema");
        let hosted = router(
            RouterState::new(
                api,
                settings,
                WorkGraph::from_storage(store).await.expect("work schema"),
            )
            .await
            .expect("state")
            .with_open_folders(folders())
            .with_board_person(hylla_work::Author::new("evan").expect("person")),
        );
        async fn call(
            app: &Router,
            path: &str,
            body: serde_json::Value,
        ) -> (StatusCode, serde_json::Value) {
            let request = axum::http::Request::post(path)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .expect("request");
            let response = oneshot(app.clone(), request).await.expect("infallible");
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
                .await
                .expect("body");
            (
                status,
                serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
            )
        }
        let new_card = serde_json::json!({
            "key": "k-1", "title": "From the app", "body": "Details", "column": "todo",
            "to": to, "attachments": [shot],
        });

        let (status, _) = call(&nobody, "/card_create", new_card.clone()).await;
        assert_eq!(status, StatusCode::NOT_IMPLEMENTED);

        let (status, made) = call(&hosted, "/card_create", new_card.clone()).await;
        assert_eq!(status, StatusCode::OK, "{made}");
        assert_eq!(made["attached"], 1);
        let card_id = made["card_id"].as_str().expect("card id").to_owned();
        let (status, again) = call(&hosted, "/card_create", new_card).await;
        assert_eq!(
            (status, again["error"].as_str()),
            (
                StatusCode::CONFLICT,
                Some("This was already saved. Check the board before sending it again.")
            )
        );
        let (status, blank) = call(
            &hosted,
            "/card_create",
            serde_json::json!({ "key": "k-2", "title": " ", "column": "todo", "to": to }),
        )
        .await;
        assert_eq!(
            (status, blank["error"].as_str()),
            (StatusCode::BAD_REQUEST, Some("Give the card a title."))
        );

        let comment = |text: &str| {
            serde_json::json!({
                "card_id": card_id, "key": "c-1", "text": text, "to": to,
                "attachments": [shot],
            })
        };
        let (status, blank) = call(&hosted, "/card_comment", comment("")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{blank}");
        let (status, said) = call(&hosted, "/card_comment", comment("See this.")).await;
        assert_eq!(status, StatusCode::OK, "{said}");
        let (status, _) = call(
            &hosted,
            "/card_comment",
            serde_json::json!({
                "card_id": "hylla.work@main/card/none", "key": "c-2", "text": "x", "to": to,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let read = crate::work_board::kanban_card(&work, &card_id)
            .await
            .expect("read")
            .free_card
            .expect("a board card");
        assert_eq!(read.author, "evan");
        assert_eq!(read.attachments.len(), 1);
        assert_eq!(read.attachments[0].author, "evan");
        assert_eq!(read.comments.len(), 1);
        assert_eq!(
            (
                read.comments[0].author.as_str(),
                read.comments[0].body.as_str()
            ),
            ("evan", "See this.")
        );
        assert_eq!(read.comments[0].attachments.len(), 1);

        // A marked copy rides its comment, linked to the card's own file; a
        // copy outside the open folders, or of a file not on the card, is
        // refused whole.
        let inked = open.join("shot-markup.png");
        std::fs::write(&inked, b"\x89PNG\r\n\x1a\ninked").expect("copy");
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let hidden = std::fs::canonicalize(elsewhere.path())
            .expect("real")
            .join("x-markup.png");
        std::fs::write(&hidden, b"\x89PNG\r\n\x1a\nx").expect("hidden");
        let original = read.attachments[0].attachment_id.clone();
        let marked = |key: &str, path: &std::path::Path, original: &str| {
            serde_json::json!({
                "card_id": card_id, "key": key, "text": "Cut off here.", "to": to,
                "markups": [{
                    "path": path,
                    "original": { "kind": "attachment", "attachment_id": original },
                }],
            })
        };
        let (status, refused) =
            call(&hosted, "/card_comment", marked("m-1", &hidden, &original)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
        let (status, refused) = call(
            &hosted,
            "/card_comment",
            marked("m-1", &inked, "hylla.work@main/attachment/none"),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");
        assert_eq!(
            refused["error"].as_str(),
            Some("The file you marked up is no longer on this card, so nothing was saved.")
        );
        let (status, said) = call(&hosted, "/card_comment", marked("m-1", &inked, &original)).await;
        assert_eq!(status, StatusCode::OK, "{said}");
        let request = axum::http::Request::get(format!("/kanban_card?id={card_id}"))
            .body(Body::empty())
            .expect("request");
        let response = oneshot(hosted.clone(), request).await.expect("infallible");
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 256 * 1024)
            .await
            .expect("body");
        let card: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
        let comments = card["free_card"]["comments"].as_array().expect("comments");
        assert_eq!(comments.len(), 2);
        let copy = &comments[1]["attachments"][0];
        assert_eq!(copy["file_name"], "shot-markup.png");
        assert_eq!(copy["copy_of"]["attachment_id"], original.as_str());
        assert_eq!(copy["copy_of"]["file_name"], "shot.png");
        assert!(
            comments[0]["attachments"][0].get("copy_of").is_none(),
            "a file that is not a copy says nothing of one"
        );
    }

    /// A host writing cards and comments as its person on a real work graph,
    /// with a folder open, and a second handle reading what the routes wrote.
    async fn hosted_card_routes() -> (
        Router,
        SettingsDb,
        WorkGraph,
        tempfile::TempDir,
        std::path::PathBuf,
        Vec<String>,
    ) {
        hosted_card_routes_in(None).await
    }

    /// [`hosted_card_routes`], whose sends are checked by the board-name
    /// locks in `sessions` when it names a folder.
    async fn hosted_card_routes_in(
        sessions: Option<std::path::PathBuf>,
    ) -> (
        Router,
        SettingsDb,
        WorkGraph,
        tempfile::TempDir,
        std::path::PathBuf,
        Vec<String>,
    ) {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        settings
            .seed_default_attachment_limits()
            .await
            .expect("limits");
        settings
            .seed_default_unsent_upload_keep()
            .await
            .expect("keep");
        settings.vocab_column_declare("todo", 1000).await.unwrap();
        settings
            .seed_default_board_recipients()
            .await
            .expect("recipients");
        let to = hylla_settings::shipped_board_recipients()
            .expect("shipped recipients")
            .default;
        let root = tempfile::tempdir().expect("root");
        let open = std::fs::canonicalize(root.path()).expect("real");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let store = Arc::new(
            SqliteStorage::open_in_memory_as(hylla_storage_sqlite::StoreRole::Work)
                .await
                .expect("work"),
        );
        let work = WorkGraph::from_storage(store.clone())
            .await
            .expect("work schema");
        let state = RouterState::new(
            api,
            settings.clone(),
            WorkGraph::from_storage(store).await.expect("work schema"),
        )
        .await
        .expect("state")
        .with_open_folders(
            crate::attachment_save::OpenFolders::new([open.clone()]).expect("open folders"),
        )
        .with_board_person(hylla_work::Author::new("evan").expect("person"));
        let hosted = router(match sessions {
            Some(dir) => state.with_board_sessions(dir),
            None => state,
        });
        (hosted, settings, work, root, open, to)
    }

    /// Through the route the desktop's HTTP transport sends to: a card that
    /// names no one goes to the declared defaults that run, and the sender is
    /// told the default it left out because it ran and runs no more; the same
    /// ended name picked by hand is refused, and nothing is stored. The lock
    /// read answers only on macOS.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn card_create_route_skips_an_ended_default_no_one_picked_and_refuses_it_picked() {
        let sessions = tempfile::tempdir().expect("lock folder");
        let (hosted, settings, work, _root, _open, _to) =
            hosted_card_routes_in(Some(sessions.path().to_path_buf())).await;
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: vec!["valv".to_owned(), "lagom".to_owned()],
            })
            .await
            .expect("recipients");
        drop(hylla_settings::claim_board_name(sessions.path(), "lagom").expect("lagom ran"));
        let _valv = hylla_settings::claim_board_name(sessions.path(), "valv").expect("valv runs");

        let (status, made) = post_json(
            &hosted,
            "/card_create",
            serde_json::json!({
                "key": "k-unpicked", "title": "For whoever runs", "column": "todo",
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{made}");
        assert_eq!(
            made["not_held"],
            serde_json::json!({"names": ["lagom"], "note": hylla_work::SKIPPED_NOTE}),
            "{made}"
        );
        let card = crate::work_board::kanban_card(&work, made["card_id"].as_str().expect("id"))
            .await
            .expect("read")
            .free_card
            .expect("a board card");
        assert_eq!(card.to, ["valv"]);

        // The control: the same ended name, picked, is refused.
        let (status, refused) = post_json(
            &hosted,
            "/card_create",
            serde_json::json!({
                "key": "k-picked", "title": "For lagom", "column": "todo",
                "to": ["valv", "lagom"],
            }),
        )
        .await;
        let not_alive = crate::card_write::RecipientError::NotAlive {
            names: vec!["lagom".to_owned()],
        };
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert_eq!(
            (&refused["error"], &refused["detail"]),
            (
                &serde_json::json!(crate::card_write::recipient_refusal(&not_alive).error),
                &serde_json::json!(not_alive.to_string()),
            ),
            "{refused}"
        );
        assert!(
            crate::work_board::kanban_card(&work, "hylla.work@main/card/k-picked")
                .await
                .expect("read")
                .free_card
                .is_none(),
            "nothing is stored"
        );
    }

    /// Through the route the desktop's HTTP transport sends to: a comment that
    /// names no one goes to the declared defaults that run, and the sender is
    /// told the default it left out because it ran and runs no more; the same
    /// ended name picked by hand is refused. The lock read answers only on
    /// macOS.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn card_comment_route_skips_an_ended_default_no_one_picked_and_refuses_it_picked() {
        let sessions = tempfile::tempdir().expect("lock folder");
        let (hosted, settings, _work, _root, _open, _to) =
            hosted_card_routes_in(Some(sessions.path().to_path_buf())).await;
        settings
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: vec!["valv".to_owned(), "lagom".to_owned()],
            })
            .await
            .expect("recipients");
        drop(hylla_settings::claim_board_name(sessions.path(), "lagom").expect("lagom ran"));
        let _valv = hylla_settings::claim_board_name(sessions.path(), "valv").expect("valv runs");
        let (status, made) = post_json(
            &hosted,
            "/card_create",
            serde_json::json!({
                "key": "k-talk", "title": "Talk here", "column": "todo", "to": ["valv"],
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{made}");
        let card_id = made["card_id"].as_str().expect("id");

        let (status, said) = post_json(
            &hosted,
            "/card_comment",
            serde_json::json!({"card_id": card_id, "key": "c-unpicked", "text": "Anyone?"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{said}");
        assert_eq!(
            said["not_held"],
            serde_json::json!({"names": ["lagom"], "note": hylla_work::SKIPPED_NOTE}),
            "{said}"
        );

        // The control: the same ended name, picked, is refused.
        let (status, refused) = post_json(
            &hosted,
            "/card_comment",
            serde_json::json!({
                "card_id": card_id, "key": "c-picked", "text": "Lagom?", "to": ["lagom"],
            }),
        )
        .await;
        let not_alive = crate::card_write::RecipientError::NotAlive {
            names: vec!["lagom".to_owned()],
        };
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert_eq!(
            (&refused["error"], &refused["detail"]),
            (
                &serde_json::json!(crate::card_write::recipient_refusal(&not_alive).error),
                &serde_json::json!(not_alive.to_string()),
            ),
            "{refused}"
        );
    }

    /// A key the flow request does not know, inside `request` too, is the
    /// typed 400 naming it, never axum's plaintext 422.
    #[tokio::test]
    async fn flow_view_refuses_an_unknown_key_with_a_typed_400_naming_it() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings, empty_work().await)
                .await
                .expect("state"),
        );
        let (status, refused) = post_json(
            &app,
            "/flow_view",
            serde_json::json!({
                "scope": "Corpus",
                "request": { "focus": "a/focus", "hops_upp": 3 },
            }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert!(
            refused["error"]
                .as_str()
                .is_some_and(|m| m.contains("hops_upp")),
            "{refused}"
        );
    }

    /// A graph step's bad request is the typed 400 naming what is wrong, never
    /// axum's plaintext 422 or a 500: an unknown key, inside `request` too, a
    /// cursor the step did not make, one with a malformed storage part, and a
    /// zero limit.
    #[tokio::test]
    async fn graph_step_refuses_a_bad_request_with_a_typed_400_naming_it() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings, empty_work().await)
                .await
                .expect("state"),
        );
        let request = |extra: (&str, serde_json::Value)| {
            let mut request = serde_json::json!({
                "starts": ["a/start"], "direction": "up", "relation": "contains",
            });
            request[extra.0] = extra.1;
            serde_json::json!({ "scope": "Corpus", "request": request })
        };
        for (name, body, named) in [
            (
                "unknown key",
                request(("limt", serde_json::json!(3))),
                "limt",
            ),
            (
                "foreign cursor",
                request(("after", serde_json::json!("rowid:4"))),
                "rowid:4",
            ),
            (
                "malformed storage part",
                request(("after", serde_json::json!("step:0:xyz"))),
                "step:0:xyz",
            ),
            (
                "zero limit",
                request(("limit", serde_json::json!(0))),
                "request.limit",
            ),
        ] {
            let (status, refused) = post_json(&app, "/graph_step", body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{name}: {refused}");
            assert!(
                refused["error"].as_str().is_some_and(|m| m.contains(named)),
                "{name}: {refused}"
            );
        }
    }

    /// A key the node-source request does not know is the typed 400 naming
    /// it, never axum's plaintext 422.
    #[tokio::test]
    async fn node_source_refuses_an_unknown_key_with_a_typed_400_naming_it() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings, empty_work().await)
                .await
                .expect("state"),
        );
        let (status, refused) = post_json(
            &app,
            "/node_source",
            serde_json::json!({ "scope": "Corpus", "id": "a/b", "lines": 3 }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert!(
            refused["error"]
                .as_str()
                .is_some_and(|m| m.contains("lines")),
            "{refused}"
        );
    }

    async fn post_json(
        app: &Router,
        path: &str,
        body: serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let request = axum::http::Request::post(path)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .expect("request");
        let response = oneshot(app.clone(), request).await.expect("infallible");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("body");
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    /// A key used again is refused with the node it saved, so a composer that
    /// sent the same words can treat them as saved. The refusal says so in a
    /// field, never only in words, and nothing new is written.
    #[tokio::test]
    async fn a_key_used_again_is_refused_naming_the_node_it_saved() {
        let (hosted, _settings, work, _root, _open, to) = hosted_card_routes().await;
        let (status, made) = post_json(
            &hosted,
            "/card_create",
            serde_json::json!({
                "key": "k-1", "title": "From the app", "column": "todo", "to": to,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{made}");
        let card_id = made["card_id"].as_str().expect("card id").to_owned();

        let comment = |key: &str, text: &str| {
            serde_json::json!({
                "card_id": card_id, "key": key, "text": text, "to": to,
            })
        };
        let (status, said) =
            post_json(&hosted, "/card_comment", comment("c-1", "First words.")).await;
        assert_eq!(status, StatusCode::OK, "{said}");

        let (status, again) =
            post_json(&hosted, "/card_comment", comment("c-1", "New words.")).await;
        assert_eq!(status, StatusCode::CONFLICT, "{again}");
        assert_eq!(again["already_saved"], serde_json::json!(true), "{again}");
        assert_eq!(again["node_id"], said["node_id"], "{again}");
        assert_eq!(
            again["error"].as_str(),
            Some("This was already saved. Check the board before sending it again.")
        );

        let (status, again) = post_json(
            &hosted,
            "/card_create",
            serde_json::json!({
                "key": "k-1", "title": "A new title", "column": "todo", "to": to,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{again}");
        assert_eq!(again["already_saved"], serde_json::json!(true), "{again}");
        assert_eq!(again["node_id"], made["card_id"], "{again}");

        let read = crate::work_board::kanban_card(&work, &card_id)
            .await
            .expect("read")
            .free_card
            .expect("a board card");
        assert_eq!(read.title, "From the app");
        assert_eq!(read.comments.len(), 1);
        assert_eq!(read.comments[0].body, "First words.");
    }

    /// New words under a new key are written, and a file saved under the
    /// earlier key links under the new one: the composer keeps that file in
    /// its box when its key changes, so the file must survive the change.
    #[tokio::test]
    async fn a_new_key_is_written_and_links_a_file_saved_under_the_earlier_one() {
        let (hosted, settings, work, _root, open, to) = hosted_card_routes().await;
        let (status, made) = post_json(
            &hosted,
            "/card_create",
            serde_json::json!({
                "key": "k-1", "title": "From the app", "column": "todo", "to": to,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{made}");
        let card_id = made["card_id"].as_str().expect("card id").to_owned();
        let comment = |key: &str, text: &str, files: &[String]| {
            serde_json::json!({
                "card_id": card_id, "key": key, "text": text, "to": to, "attachments": files,
            })
        };
        let (status, said) = post_json(
            &hosted,
            "/card_comment",
            comment("c-1", "First words.", &[]),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{said}");

        // Added after the first send, while its key was still the box's.
        let later = open.join("later.png");
        std::fs::write(&later, b"\x89PNG\r\n\x1a\nlater").expect("png");
        let later = later.display().to_string();
        settings
            .unsent_upload_record("c-1", &later)
            .await
            .expect("saved for the first send");

        let (status, second) = post_json(
            &hosted,
            "/card_comment",
            comment("c-2", "New words.", std::slice::from_ref(&later)),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{second}");
        assert_eq!(second["attached"], 1, "{second}");
        assert_ne!(second["node_id"], said["node_id"]);
        assert!(
            std::path::Path::new(&later).exists(),
            "the linked file stays"
        );

        let read = crate::work_board::kanban_card(&work, &card_id)
            .await
            .expect("read")
            .free_card
            .expect("a board card");
        let bodies: Vec<&str> = read.comments.iter().map(|c| c.body.as_str()).collect();
        assert_eq!(bodies, ["First words.", "New words."]);
        assert_eq!(read.comments[1].attachments.len(), 1);
        assert_eq!(read.comments[1].attachments[0].file_name, "later.png");
    }

    /// `/ui_layout` round-trips the one layout row, refuses an invalid layout
    /// with a 400 that leaves the saved one standing, and reset forgets it.
    #[tokio::test]
    async fn ui_layout_route_saves_refuses_and_resets_the_row() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings, empty_work().await)
                .await
                .expect("state"),
        );
        let send = |method: &str, body: Option<serde_json::Value>| {
            let request = axum::http::Request::builder()
                .method(method)
                .uri("/ui_layout")
                .header(header::CONTENT_TYPE, "application/json")
                .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
                .expect("request");
            oneshot(app.clone(), request)
        };
        let read = |response: Response| async move {
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
                .await
                .expect("body");
            (
                status,
                serde_json::from_slice::<serde_json::Value>(&bytes).unwrap_or_default(),
            )
        };
        let layout = serde_json::json!({
            "version": 1,
            "primarySide": "right",
            "regions": { "primary": ["explorer"], "secondary": ["board"], "main": ["terminal", "board"] },
            "active": { "primary": "explorer", "secondary": null },
            "chosen": { "primary": "explorer", "secondary": "board" },
            "minimized": [],
            "sizes": { "primary": 300.0 }
        });

        let (status, body) = read(send("GET", None).await.expect("get")).await;
        assert_eq!((status, body), (StatusCode::OK, serde_json::Value::Null));

        let saved = send("POST", Some(layout.clone())).await.expect("post");
        assert_eq!(saved.status(), StatusCode::NO_CONTENT);
        let (status, body) = read(send("GET", None).await.expect("get")).await;
        assert_eq!((status, body), (StatusCode::OK, layout.clone()));

        let mut bad = layout.clone();
        bad["minimized"] = serde_json::json!(["graph"]);
        let (status, body) = read(send("POST", Some(bad)).await.expect("post")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.to_string().contains("graph"), "{body}");
        let (_, body) = read(send("GET", None).await.expect("get")).await;
        assert_eq!(body, layout, "a refused write leaves the saved layout");

        let (status, body) = read(send("DELETE", None).await.expect("delete")).await;
        assert_eq!(
            (status, body),
            (StatusCode::OK, serde_json::Value::Bool(true))
        );
        let (_, body) = read(send("GET", None).await.expect("get")).await;
        assert_eq!(body, serde_json::Value::Null);
    }

    /// Both prompt writes are judged against the shipped layer beneath the
    /// rows, as ingest resolves it. Nothing here seeds prompts, so a shipped
    /// component has no row and only the layer makes it exist: a body written
    /// into it lands, and a create reusing its name is a 409 naming it. A route
    /// judging the rows alone answers 404 to the body and 204 to the create.
    /// The devserver seeds at start, so its socket tests cannot see this.
    #[tokio::test]
    async fn prompt_writes_see_a_shipped_component_beneath_the_rows() {
        let component = hylla_workflow::shipped_prompt_components()
            .expect("shipped prompt set")
            .first()
            .expect("the shipped set holds a component")
            .name
            .as_str()
            .to_owned();
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings.clone(), empty_work().await)
                .await
                .expect("state"),
        );
        let post = |uri: &str, body: serde_json::Value| {
            let request = axum::http::Request::post(uri)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .expect("request");
            oneshot(app.clone(), request)
        };
        let text = |response: Response| async move {
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
                .await
                .expect("body");
            (status, String::from_utf8_lossy(&bytes).into_owned())
        };
        assert!(
            settings
                .group_list(None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "the shipped component must have no row, or the rows alone decide"
        );

        let (status, body) = text(
            post(
                "/prompt",
                serde_json::json!({
                    "prompt_group": component, "node_type": "code.fn",
                    "action": "summarize", "template": "summarize it.",
                }),
            )
            .await
            .expect("infallible"),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::NO_CONTENT,
            "body into {component}: {body}"
        );

        let (status, body) = text(
            post(
                "/prompt_group",
                serde_json::json!({"name": component, "description": "mine"}),
            )
            .await
            .expect("infallible"),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::CONFLICT,
            "create of {component}: {body}"
        );
        assert!(
            body.contains(&component),
            "the refusal must name it: {body}"
        );
    }

    /// `POST /card_answer` on a host with no runner is a typed 501 naming why, never a 200 for an
    /// answer nothing would act on.
    #[tokio::test]
    async fn card_answer_route_without_a_runner_is_refused_as_not_hosted() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings, empty_work().await)
                .await
                .expect("state"),
        );
        let request = axum::http::Request::post("/card_answer")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::json!({"card_id": "c", "question_id": "q", "text": "t", "to": ["o"]})
                    .to_string(),
            ))
            .expect("request");
        let response = oneshot(app, request).await.expect("infallible");
        assert_eq!(response.status(), StatusCode::NOT_IMPLEMENTED);
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("body");
        let body: serde_json::Value = serde_json::from_slice(&bytes).expect("json body");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|m| m.contains("runs no workflows")),
            "{body}"
        );
    }

    /// "Try again" for meaning search on a host that makes no index, having no answer runner, is
    /// a typed 501 naming why, never a 200 that tries nothing.
    #[tokio::test]
    async fn board_search_retry_without_a_runner_is_refused_as_not_hosted() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings, empty_work().await)
                .await
                .expect("state"),
        );
        let request = axum::http::Request::post("/board_search_retry")
            .body(Body::empty())
            .expect("request");
        let response = oneshot(app, request).await.expect("infallible");
        assert_eq!(response.status(), StatusCode::NOT_IMPLEMENTED);
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("body");
        let body: serde_json::Value = serde_json::from_slice(&bytes).expect("json body");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|m| m.contains("runs no workflows")),
            "{body}"
        );
    }

    /// A host that knows why it cannot answer says so in the 501 body, so the FE alert names the
    /// declaration to add rather than a generic refusal.
    #[tokio::test]
    async fn card_answer_route_not_hosted_names_the_hosts_reason() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings, empty_work().await)
                .await
                .expect("state")
                .without_card_answer("declare data_dir to answer cards"),
        );
        let request = axum::http::Request::post("/card_answer")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::json!({"card_id": "c", "question_id": "q", "text": "t", "to": ["o"]})
                    .to_string(),
            ))
            .expect("request");
        let response = oneshot(app, request).await.expect("infallible");
        assert_eq!(response.status(), StatusCode::NOT_IMPLEMENTED);
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("body");
        let body: serde_json::Value = serde_json::from_slice(&bytes).expect("json body");
        assert_eq!(body["error"], "declare data_dir to answer cards", "{body}");
    }

    /// A change only the card's maker may make, and a send that names no one,
    /// are the caller's to put right: 400, in the board's own words.
    #[test]
    fn a_card_change_not_allowed_is_the_callers_to_put_right() {
        use hylla_work::BoardControlError as B;

        for (refusal, words) in [
            (
                B::NotTheAuthor {
                    between_agents: true,
                    maker: "orchestrator".into(),
                    editors: vec!["librarian".into()],
                },
                "Only orchestrator, who made this card, or librarian, whom it names to edit it",
            ),
            (
                B::EditorsRefused {
                    reason: "Only orchestrator, who made this card, names who may edit it".into(),
                },
                "names who may edit it",
            ),
            (
                B::NoRecipients {
                    title: "Idea".into(),
                    column: "Drafts".into(),
                },
                "goes to no one yet, so it stays in Drafts",
            ),
        ] {
            let change = CardChangeError::of("c", refusal);
            assert!(
                matches!(change, CardChangeError::NotAllowed(_)),
                "{change:?}"
            );
            let http = SettingsHttpError::from(change);
            assert!(
                matches!(&http, SettingsHttpError::Bad(said) if said.contains(words)),
                "{http:?}"
            );
            assert_eq!(http.into_response().status(), StatusCode::BAD_REQUEST);
        }
    }

    /// Every refusal an answer can meet reaches the wire at its own status: the caller's blank
    /// text is 400, an id naming nothing on that card 404, a gate no longer taking answers 409,
    /// and everything the request cannot cause or correct 500.
    #[test]
    fn card_answer_errors_map_to_their_statuses() {
        use hylla_runtime::run::DeclaredRunError;

        let status = |e: CardAnswerError| SettingsHttpError::from(e).into_response().status();
        let cases: Vec<(&str, CardAnswerError, StatusCode)> = vec![
            (
                "blank",
                CardAnswerError::EmptyAnswer,
                StatusCode::BAD_REQUEST,
            ),
            (
                "unknown card",
                CardAnswerError::UnknownCard {
                    card_id: "c".into(),
                },
                StatusCode::NOT_FOUND,
            ),
            (
                "unknown question",
                CardAnswerError::UnknownQuestion {
                    question_id: "q".into(),
                },
                StatusCode::NOT_FOUND,
            ),
            (
                "question not on card",
                CardAnswerError::QuestionNotOnCard {
                    question_id: "q".into(),
                    card_id: "c".into(),
                },
                StatusCode::NOT_FOUND,
            ),
            (
                "board question already answered",
                CardAnswerError::AlreadyAnswered {
                    question_id: "q".into(),
                },
                StatusCode::CONFLICT,
            ),
            (
                "answered",
                CardAnswerError::GateNotWaiting {
                    run_id: "r".into(),
                    step_key: "s".into(),
                    state: "answered",
                },
                StatusCode::CONFLICT,
            ),
            (
                "expired",
                CardAnswerError::GateExpired {
                    run_id: "r".into(),
                    step_key: "s".into(),
                    deadline_ms: 1,
                },
                StatusCode::CONFLICT,
            ),
            (
                "settings",
                CardAnswerError::Settings(SettingsError::CorruptRow("bad".into())),
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            (
                "board",
                CardAnswerError::Board(KanbanBoardError::Corrupt {
                    id: "c".into(),
                    reason: "bad".into(),
                }),
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            (
                "work",
                CardAnswerError::Work(hylla_work::WorkError::EmptyAuthor),
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            (
                "config",
                CardAnswerError::Config(Arc::new(hylla_config::ConfigError::EmptyPathValue {
                    key: "data_dir".into(),
                })),
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            (
                "resume",
                CardAnswerError::Resume(Box::new(DeclaredRunError::RunNotAdmitted {
                    run_id: "r".into(),
                })),
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
        ];
        for (name, err, want) in cases {
            assert_eq!(status(err), want, "{name}");
        }
    }

    /// Drives a service to completion for ONE request: `poll_ready` then
    /// `call`. `tower::ServiceExt::oneshot` semantics without a `tower` edge —
    /// `axum::ServiceExt` has `Service` as its supertrait, so the bound alone
    /// brings both methods into scope.
    async fn oneshot<S>(mut service: S, request: Request) -> Result<S::Response, S::Error>
    where
        S: axum::ServiceExt<Request>,
    {
        std::future::poll_fn(|cx| service.poll_ready(cx)).await?;
        service.call(request).await
    }

    /// The library router answers a real route in-process with the byte shape
    /// `FeApi` itself serializes to: a host serving this table serves the
    /// devserver's `/artifacts` contract, not a look-alike. The fixture is
    /// non-empty, so an empty `[]` from an unwired route cannot pass.
    #[tokio::test]
    async fn router_serves_list_artifacts_in_process() {
        let storage = SqliteStorage::open_in_memory().await.expect("corpus");
        Storage::ensure_schema(&storage).await.expect("schema");
        let artifact = ArtifactRef::new("hylla-fixture/router", "main").expect("artifact");
        storage
            .upsert_artifact(
                &artifact,
                &ArtifactMeta {
                    display_name: "router-fixture".to_string(),
                    latest_version: hylla_model::Snapshot::new(1),
                    split_label: None,
                    structural_only: false,
                },
            )
            .await
            .expect("upsert_artifact");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(storage)));
        let expected =
            serde_json::to_value(api.list_artifacts().await.expect("list")).expect("json");

        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let app = router(
            RouterState::new(api, settings, empty_work().await)
                .await
                .expect("state"),
        );

        let request = axum::http::Request::get("/artifacts")
            .body(Body::empty())
            .expect("request");
        let response = oneshot(app, request).await.expect("infallible");
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("body");
        let body: serde_json::Value = serde_json::from_slice(&bytes).expect("json body");

        assert_eq!(body, expected, "route body must be FeApi's own shape");
        let rows = body.as_array().expect("a JSON array");
        assert_eq!(rows.len(), 1, "exactly the seeded artifact: {body}");
        assert_eq!(rows[0]["meta"]["display_name"], "router-fixture");
    }

    /// An empty harness table cannot supply the `updated_at` donor, so state
    /// construction refuses rather than seeding behind the host's back.
    #[tokio::test]
    async fn router_state_refuses_an_unseeded_settings_db() {
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        assert!(matches!(
            RouterState::new(api, settings, empty_work().await).await,
            Err(RouterStateError::NoHarnessProfile)
        ));
    }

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
    /// the shell splitting `hylla-harness/src/profile.rs` forbids.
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
    /// and corruption/backend = 500. Locks the transport contract.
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
                prompt_group: ProfileName::parse("any").expect("name"),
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

    #[tokio::test]
    async fn admission_errors_preserve_their_source_and_retry_only_busy() {
        use hylla_settings::AdmissionError;

        let task = tokio::spawn(std::future::pending::<()>());
        task.abort();
        let join = task.await.expect_err("aborted admission task");
        let cases = [
            (
                AdmissionError::Busy,
                StatusCode::SERVICE_UNAVAILABLE,
                Some("1"),
            ),
            (
                AdmissionError::WrongRoot,
                StatusCode::INTERNAL_SERVER_ERROR,
                None,
            ),
            (
                AdmissionError::Io(std::io::Error::other("admission I/O sentinel")),
                StatusCode::INTERNAL_SERVER_ERROR,
                None,
            ),
            (
                AdmissionError::Join(join),
                StatusCode::INTERNAL_SERVER_ERROR,
                None,
            ),
        ];
        for (source, status, retry_after) in cases {
            let source_message = source.to_string();
            let error = SettingsError::from(source);
            assert_eq!(
                std::error::Error::source(&error)
                    .expect("admission source is retained")
                    .to_string(),
                source_message
            );
            let message = error.to_string();
            let response = SettingsHttpError::Settings(error).into_response();
            assert_eq!(response.status(), status, "{message}");
            assert_eq!(
                response
                    .headers()
                    .get(header::RETRY_AFTER)
                    .map(|value| value.to_str().expect("Retry-After is ASCII")),
                retry_after,
                "{message}"
            );
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("error body");
            let body: serde_json::Value = serde_json::from_slice(&body).expect("error JSON");
            assert_eq!(body, serde_json::json!({ "error": message }));
        }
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
            profile_name: Some(profile.to_owned()),
            model: "opus".to_owned(),
            base_policy_ref: "researcher".to_owned(),
            upstream_command: "claude".to_owned(),
            upstream_args: vec!["--ARGV-SENTINEL".to_owned()],
            upstream_env_names: vec!["ENV_NAME_SENTINEL".to_owned()],
            updated_at: stamp,
            deny_set_ref: None,
            effort: None,
            max_turns: None,
        };
        db.routes_set(&route("claude")).await.expect("route");

        let state = RouterState {
            api: Arc::new(LiveFeApi::new(Arc::new(
                SqliteStorage::open_in_memory().await.expect("corpus"),
            ))),
            settings: Arc::new(db),
            harness_ts_donor: Arc::new(donor),
            corpus_write: Arc::new(Mutex::new(())),
            settings_write: Arc::new(Mutex::new(())),
            work: Arc::new(empty_work().await),
            card_answer: CardAnswerHost::NotHosted(NO_WORKFLOWS.into()),
            workflow_start: WorkflowStartHost::NotHosted(NO_START.into()),
            uploads: Arc::default(),
            open_folders: Arc::default(),
            board_person: None,
            board_cascade: None,
            board_sessions: None,
            recovery: None,
            recovery_sessions: None,
            #[cfg(feature = "devserver")]
            name_holds: None,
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
        for leaked in ["--ARGV-SENTINEL", "ENV_NAME_SENTINEL", "researcher", "opus"] {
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
            profile_name: Some("claude".to_owned()),
            model: "opus".to_owned(),
            base_policy_ref: "researcher".to_owned(),
            upstream_command: "claude".to_owned(),
            upstream_args: vec!["--ARGV-SENTINEL".to_owned()],
            upstream_env_names: vec!["ENV_NAME_SENTINEL".to_owned()],
            updated_at: donor.updated_at,
            deny_set_ref: None,
            effort: None,
            max_turns: None,
        })
        .await
        .expect("route");

        let state = RouterState {
            api: Arc::new(LiveFeApi::new(Arc::new(
                SqliteStorage::open_in_memory().await.expect("corpus"),
            ))),
            settings: Arc::new(db),
            harness_ts_donor: Arc::new(donor),
            corpus_write: Arc::new(Mutex::new(())),
            settings_write: Arc::new(Mutex::new(())),
            work: Arc::new(empty_work().await),
            card_answer: CardAnswerHost::NotHosted(NO_WORKFLOWS.into()),
            workflow_start: WorkflowStartHost::NotHosted(NO_START.into()),
            uploads: Arc::default(),
            open_folders: Arc::default(),
            board_person: None,
            board_cascade: None,
            board_sessions: None,
            recovery: None,
            recovery_sessions: None,
            #[cfg(feature = "devserver")]
            name_holds: None,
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
            profile_name: Some(donor.name.clone()),
            model: "opus".to_owned(),
            base_policy_ref: "researcher".to_owned(),
            upstream_command: "claude".to_owned(),
            upstream_args: vec!["--ARGV-SENTINEL".to_owned()],
            upstream_env_names: vec!["SYNTHETIC_TOKEN_NAME".to_owned(), placeholder.to_owned()],
            updated_at: donor.updated_at,
            deny_set_ref: None,
            effort: None,
            max_turns: None,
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

    /// A blank or whitespace effort is the caller's to fix: a 400 naming the column, and the
    /// stored row keeps its declared effort.
    #[tokio::test]
    async fn route_blank_effort_is_a_400_and_keeps_the_row() {
        for bad in ["", "lo w"] {
            let (app, db) = harness_app().await;
            let stored = seeded_route(&db).await;
            let mut body = serde_json::to_value(
                AgentRouteWire::from_row(stored.clone()).expect("a stored route names a profile"),
            )
            .expect("json");
            body["effort"] = serde_json::Value::from(bad);
            let response = oneshot(app, route_post(&body)).await.expect("infallible");
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{bad:?}");
            let text = String::from_utf8(
                axum::body::to_bytes(response.into_body(), 64 * 1024)
                    .await
                    .expect("body")
                    .to_vec(),
            )
            .expect("utf8");
            assert!(text.contains("agent_routes.effort"), "{bad:?}: {text}");
            let after = db
                .routes_get(&stored.agent_type)
                .await
                .expect("get")
                .expect("row");
            assert_eq!(after.effort, stored.effort, "{bad:?}");
        }
    }

    /// A router over a seeded settings db, plus a handle to read that db back.
    async fn harness_app() -> (Router, Arc<SettingsDb>) {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let state = RouterState::new(api, settings, empty_work().await)
            .await
            .expect("state");
        let db = Arc::clone(&state.settings);
        (router(state), db)
    }

    /// `POST /harness` with `body` as JSON.
    fn harness_post(body: &serde_json::Value) -> Request {
        axum::http::Request::post("/harness")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .expect("request")
    }

    /// A seeded profile rendered as the wire body a client would send.
    async fn seeded_wire(db: &SettingsDb, name: &str) -> serde_json::Value {
        let row = db
            .harness_get(name)
            .await
            .expect("get")
            .expect("seeded row");
        serde_json::to_value(HarnessWire::from_profile(row)).expect("wire json")
    }

    /// A profile declaring a non-NAME `env_names` element is a 400 through the
    /// REAL handler, locating the element without echoing it (it may be a
    /// pasted secret), and the stored row is untouched.
    #[tokio::test]
    async fn harness_env_name_refusal_is_a_400_locating_the_element_without_echoing_it() {
        let placeholder = "QZSYNTHETICPLACEHOLDERVALUE9X4TVB8";
        let (app, db) = harness_app().await;
        let before = db.harness_get("claude").await.expect("get").expect("row");
        let mut body = seeded_wire(&db, "claude").await;
        body["env_names"] = serde_json::json!(["PATH", placeholder]);

        let response = oneshot(app, harness_post(&body)).await.expect("infallible");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("body");
        let text = String::from_utf8(bytes.to_vec()).expect("utf8 body");
        assert!(text.contains("env_names"), "no column: {text}");
        assert!(text.contains("element 1"), "no position: {text}");
        assert!(!text.contains(placeholder), "echoed the element: {text}");
        let after = db.harness_get("claude").await.expect("get").expect("row");
        assert_eq!(after.env_names, before.env_names);
    }

    /// An update that omits `env_names` is refused, not read as "none": the
    /// write replaces the row, so a default would silently strip the declared
    /// pass-through and fail the next spawn far from this edit.
    #[tokio::test]
    async fn harness_post_without_env_names_is_refused_and_keeps_the_row() {
        let (app, db) = harness_app().await;
        let before = db.harness_get("claude").await.expect("get").expect("row");
        assert!(
            !before.env_names.is_empty(),
            "precondition: the seeded row declares names"
        );
        let mut body = seeded_wire(&db, "claude").await;
        body.as_object_mut()
            .expect("object")
            .remove("env_names")
            .expect("wire carries env_names");

        let response = oneshot(app, harness_post(&body)).await.expect("infallible");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("body");
        let text = String::from_utf8(bytes.to_vec()).expect("utf8 body");
        assert!(
            text.contains("env_names"),
            "refusal does not name it: {text}"
        );
        let after = db.harness_get("claude").await.expect("get").expect("row");
        assert_eq!(after.env_names, before.env_names);
    }

    /// A stored route whose every declared column is non-default, so a write
    /// that dropped any one of them is visible in the read-back.
    async fn seeded_route(db: &SettingsDb) -> AgentRouteRow {
        let donor = db.harness_get("claude").await.expect("get").expect("row");
        let stored = AgentRouteRow {
            agent_type: "enricher".to_owned(),
            kind: "claude-code".to_owned(),
            profile_name: Some(donor.name.clone()),
            model: "opus".to_owned(),
            base_policy_ref: "researcher".to_owned(),
            upstream_command: "claude".to_owned(),
            upstream_args: vec!["-p".to_owned(), "b c".to_owned()],
            upstream_env_names: vec!["SYNTHETIC_TOKEN_NAME".to_owned()],
            updated_at: donor.updated_at,
            deny_set_ref: Some("claude-default".to_owned()),
            effort: Some("low".to_owned()),
            max_turns: None,
        };
        db.routes_set(&stored).await.expect("seed route");
        db.routes_get("enricher").await.expect("get").expect("row")
    }

    fn route_post(body: &serde_json::Value) -> axum::http::Request<Body> {
        axum::http::Request::post("/routes")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .expect("request")
    }

    /// Posting back exactly what was listed leaves every declared column as
    /// stored: an edit that re-sends the row must never wipe a column the
    /// wire failed to carry.
    #[tokio::test]
    async fn route_post_of_the_listed_row_keeps_every_declared_column() {
        let (app, db) = harness_app().await;
        let stored = seeded_route(&db).await;
        let body = serde_json::to_value(
            AgentRouteWire::from_row(stored.clone()).expect("a stored route names a profile"),
        )
        .expect("wire");

        let response = oneshot(app, route_post(&body)).await.expect("infallible");
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let after = db.routes_get("enricher").await.expect("get").expect("row");
        assert_eq!(after.upstream_args, stored.upstream_args);
        assert_eq!(after.upstream_env_names, stored.upstream_env_names);
        assert_eq!(after.deny_set_ref, stored.deny_set_ref);
        assert_eq!(after.effort, stored.effort);
    }

    /// A route update omitting any declared column is refused, not read as
    /// "none": the write replaces the row, so a default would silently strip
    /// what is stored. `deny_set_ref: null` stays a valid explicit absence.
    #[tokio::test]
    async fn route_post_omitting_a_declared_column_is_refused_and_keeps_the_row() {
        for field in [
            "upstream_args",
            "upstream_env_names",
            "deny_set_ref",
            "effort",
        ] {
            let (app, db) = harness_app().await;
            let stored = seeded_route(&db).await;
            let mut body = serde_json::to_value(
                AgentRouteWire::from_row(stored.clone()).expect("a stored route names a profile"),
            )
            .expect("wire");
            body.as_object_mut()
                .expect("object")
                .remove(field)
                .unwrap_or_else(|| panic!("wire carries {field}"));

            let response = oneshot(app, route_post(&body)).await.expect("infallible");
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{field}");
            let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
                .await
                .expect("body");
            let text = String::from_utf8(bytes.to_vec()).expect("utf8 body");
            assert!(
                text.contains(field),
                "refusal does not name {field}: {text}"
            );
            let after = db.routes_get("enricher").await.expect("get").expect("row");
            assert_eq!(after.upstream_args, stored.upstream_args, "{field}");
            assert_eq!(
                after.upstream_env_names, stored.upstream_env_names,
                "{field}"
            );
            assert_eq!(after.deny_set_ref, stored.deny_set_ref, "{field}");
            assert_eq!(after.effort, stored.effort, "{field}");
        }

        let (app, db) = harness_app().await;
        let stored = seeded_route(&db).await;
        let mut body = serde_json::to_value(
            AgentRouteWire::from_row(stored).expect("a stored route names a profile"),
        )
        .expect("wire");
        body["deny_set_ref"] = serde_json::Value::Null;
        let response = oneshot(app, route_post(&body)).await.expect("infallible");
        assert_eq!(
            response.status(),
            StatusCode::NO_CONTENT,
            "null is a declaration"
        );
        let after = db.routes_get("enricher").await.expect("get").expect("row");
        assert_eq!(after.deny_set_ref, None);
    }

    /// A minimal valid model-setting payload (model id only).
    fn model_setting(model: &str) -> AlgoModelSetting {
        AlgoModelSetting {
            model: model.into(),
            reasoning_effort: None,
            max_input_tokens: None,
            max_batch_tokens: None,
            max_batch_items: None,
            max_batch_bytes: None,
            embedding_dim: None,
            request_dimensions: None,
            tokenizer: None,
            fallback_policy: None,
            margin: None,
        }
    }

    /// The developer's own route, as `README.md` declares it.
    fn openrouter_setting() -> ProviderSetting {
        ProviderSetting {
            base_url: "https://openrouter.ai/api/v1".into(),
            auth_mode: "api_key".into(),
            key_env_var: Some("OPENROUTER_API_KEY".into()),
            timeout_ms: 30_000,
            connect_timeout_ms: 5_000,
            response_format: None,
            request_extra: None,
        }
    }

    /// The HTTP door stores a NAME and REFUSES a pasted VALUE, against a REAL
    /// in-memory `SettingsDb`.
    ///
    /// Positive control first: the same call path accepts the real NAME and the
    /// row reads back, so the refusal below cannot be a blanket one.
    #[tokio::test]
    async fn provider_settings_store_a_name_and_refuse_a_pasted_value() {
        let db = SettingsDb::open_in_memory().await.expect("open");

        store_provider_setting(
            &db,
            &ProviderSettingWire {
                provider_id: "openrouter".into(),
                setting: openrouter_setting(),
                updated_at: 0,
                fault: None,
            },
            false,
        )
        .await
        .expect("positive control: a declared NAME is stored");

        let listed = fetch_provider_settings(&db).await.expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].provider_id, "openrouter");
        assert_eq!(listed[0].setting.base_url, "https://openrouter.ai/api/v1");
        assert_eq!(
            listed[0].setting.key_env_var.as_deref(),
            Some("OPENROUTER_API_KEY")
        );
        assert!(listed[0].updated_at > 0);

        // A pasted key VALUE where the NAME belongs: 400 before the write.
        const PASTE: &str = "sk-or-v1-9f3c2b7a41de8c05b6a29d7e4f10c83b";
        let mut pasted = openrouter_setting();
        pasted.key_env_var = Some(PASTE.into());
        let err = store_provider_setting(
            &db,
            &ProviderSettingWire {
                provider_id: "openrouter".into(),
                setting: pasted,
                updated_at: 0,
                fault: None,
            },
            false,
        )
        .await
        .expect_err("a pasted VALUE must be refused");
        let SettingsHttpError::Bad(message) = err else {
            panic!("expected a 400 refusal, got {err:?}");
        };
        assert!(
            !message.contains(PASTE) && !message.contains("9f3c2b7a"),
            "the refusal rendered the paste: {message}"
        );

        // And the stored row is still the NAME — nothing was overwritten.
        let after = fetch_provider_settings(&db).await.expect("list2");
        assert_eq!(after.len(), 1);
        assert_eq!(
            after[0].setting.key_env_var.as_deref(),
            Some("OPENROUTER_API_KEY"),
            "a refused write must leave the declared NAME untouched"
        );

        // No field on the wire can carry a VALUE past that screen.
        let decoded = serde_json::from_str::<ProviderSettingWire>(
            r#"{"provider_id":"openrouter","setting":{"base_url":"https://openrouter.ai/api/v1",
                "auth_mode":"api_key","key_env_var":"OPENROUTER_API_KEY","timeout_ms":30000,
                "connect_timeout_ms":5000,"api_key":"sk-or-v1-deadbeef"}}"#,
        );
        match decoded {
            Ok(_) => panic!("an invented secret field must fail loud"),
            Err(e) => assert!(format!("{e}").contains("api_key"), "names the field: {e}"),
        }
    }

    /// THE ROUTE ITSELF, not its handlers: a declaration POSTed to
    /// `/provider_settings` reads back from `GET /provider_settings` through
    /// `router()`.
    ///
    /// The handler test above passes with the route table unwired — an FE
    /// calling this path would get 404 and the endpoint would be declarable
    /// only by hand. Only a request driven through `router` can see that.
    #[tokio::test]
    async fn router_round_trips_a_provider_declaration_over_http() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings, empty_work().await)
                .await
                .expect("state"),
        );

        let declared = serde_json::json!({
            "provider_id": "openrouter",
            "setting": {
                "base_url": "https://openrouter.ai/api/v1",
                "auth_mode": "api_key",
                "key_env_var": "OPENROUTER_API_KEY",
                "timeout_ms": 30_000,
                "connect_timeout_ms": 5_000,
            }
        });
        let post = axum::http::Request::post("/provider_settings")
            .header("content-type", "application/json")
            .body(Body::from(declared.to_string()))
            .expect("request");
        let response = oneshot(app.clone(), post).await.expect("infallible");
        assert_eq!(
            response.status(),
            StatusCode::NO_CONTENT,
            "POST /provider_settings answered {} (an unwired route is 404)",
            response.status()
        );

        let get = axum::http::Request::get("/provider_settings")
            .body(Body::empty())
            .expect("request");
        let response = oneshot(app, get).await.expect("infallible");
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("body");
        let listed: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
        let rows = listed.as_array().expect("a JSON array");
        assert_eq!(rows.len(), 1, "got {listed}");
        assert_eq!(rows[0]["provider_id"], "openrouter");
        assert_eq!(rows[0]["setting"], declared["setting"]);
    }

    /// Through `router()`: a kept edit is listed with both sides, a reset takes the shipped
    /// row back and empties the list, and a row nothing ships is a 404.
    #[tokio::test]
    async fn router_reviews_and_resets_a_kept_edit_over_http() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed");
        settings
            .seed_default_ingest_declarations()
            .await
            .expect("seed");
        settings
            .lsp_set(&hylla_settings::LspServer {
                language: "rust".into(),
                command: "rust-analyzer".into(),
                args: vec![],
                root_markers: Some(vec!["Cargo.toml".into(), "Cargo.lock".into()]),
                install_hint: None,
            })
            .await
            .expect("edit");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        let app = router(
            RouterState::new(api, settings, empty_work().await)
                .await
                .expect("state"),
        );
        let list = || {
            axum::http::Request::get("/shipped_differences")
                .body(Body::empty())
                .expect("request")
        };
        let reset = |id: &str| {
            axum::http::Request::post("/shipped_reset")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::json!({ "id": id }).to_string()))
                .expect("request")
        };
        let body = |response: Response| async move {
            let bytes = axum::body::to_bytes(response.into_body(), 256 * 1024)
                .await
                .expect("body");
            serde_json::from_slice::<serde_json::Value>(&bytes).expect("json")
        };

        let response = oneshot(app.clone(), list()).await.expect("infallible");
        assert_eq!(response.status(), StatusCode::OK);
        let listed = body(response).await;
        assert_eq!(listed[0]["id"], "lsp_servers/rust", "{listed}");
        assert_eq!(
            listed[0]["yours"]["root_markers"],
            serde_json::json!(["Cargo.toml", "Cargo.lock"])
        );

        let response = oneshot(app.clone(), reset("lsp_servers/rust"))
            .await
            .expect("infallible");
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let listed = body(oneshot(app.clone(), list()).await.expect("infallible")).await;
        assert_eq!(listed, serde_json::json!([]));

        let response = oneshot(app, reset("lsp_servers/zig"))
            .await
            .expect("infallible");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            body(response).await["error"],
            "`lsp_servers/zig` has no shipped default to reset to; \
             `hylla settings review` lists settings you can reset"
        );
    }

    /// `store_model_setting` + `fetch_model_settings` against a REAL in-memory
    /// `SettingsDb` (no mocks): valid upsert round-trips; an invalid payload
    /// 400s BEFORE the write so nothing leaks; the list prefix-strip recovers
    /// `algo_id` exactly; delete-miss surfaces via `setting_delete` = false.
    #[tokio::test]
    async fn model_settings_crud_validation_and_no_leak() {
        let db = SettingsDb::open_in_memory().await.expect("open");

        let mut s = model_setting("openrouter/z-ai/glm-5.3-flash");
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
        assert_eq!(listed[0].setting.model, "openrouter/z-ai/glm-5.3-flash");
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

    /// A typo'd top-level wire key is a LOUD deserialize error (would surface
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

    /// An HTTP upsert lands under the canonical `models.<algo>` key (the shared
    /// builder) and is recovered by the shared strip — parity with the
    /// MCP/Tauri surfaces (one row, no divergent `model_settings.` prefix).
    #[tokio::test]
    async fn upsert_lands_under_canonical_shared_key() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        store_model_setting(
            &db,
            &ModelSettingWire {
                algo_id: "summary".into(),
                setting: model_setting("openrouter/z-ai/glm-5.3-flash"),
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

    /// HTTP-core parity: create-only succeeds once, duplicate maps to the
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
            caused_by: None,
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

    /// The host's real declaration port, parked inside its declaration read
    /// until released, so a test can hold an ingest open for as long as a
    /// language server would.
    struct ParkedGate {
        inner: crate::api::SettingsPromptGate,
        entered: Arc<tokio::sync::Notify>,
        release: Arc<tokio::sync::Notify>,
    }

    #[async_trait::async_trait]
    impl crate::api::PromptProfileGate for ParkedGate {
        async fn ingest_declaration(
            &self,
            artifact_type: &str,
            prompt_set: &str,
        ) -> Result<crate::api::IngestDeclared, FeError> {
            self.entered.notify_one();
            self.release.notified().await;
            self.inner
                .ingest_declaration(artifact_type, prompt_set)
                .await
        }
        async fn record_prompt_set(
            &self,
            artifact: &ArtifactRef,
            set: &str,
        ) -> Result<(), FeError> {
            self.inner.record_prompt_set(artifact, set).await
        }
        async fn ingest_choices(&self) -> Result<crate::dto::IngestChoices, FeError> {
            self.inner.ingest_choices().await
        }
        async fn set_type_default(&self, kind: &str, set: Option<&str>) -> Result<(), FeError> {
            self.inner.set_type_default(kind, set).await
        }
    }

    /// An ingest runs for seconds against the corpus; a settings save touches a
    /// different database and must not queue behind it. Parallel e2e specs
    /// ingest while another saves a setting, and a save held for the length of
    /// an ingest reads as a form that never closes.
    #[tokio::test]
    async fn a_settings_write_does_not_wait_for_an_ingest_in_flight() {
        let db = SettingsDb::open_in_memory().await.expect("open settings");
        db.seed_default_harness_profiles().await.expect("seed");
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let api: Arc<dyn FeApi> = Arc::new(
            LiveFeApi::new(Arc::new(
                SqliteStorage::open_in_memory().await.expect("corpus"),
            ))
            .with_prompt_profile_gate(Arc::new(ParkedGate {
                inner: crate::api::SettingsPromptGate::new(db.clone()),
                entered: Arc::clone(&entered),
                release: Arc::clone(&release),
            })),
        );
        let state = RouterState::new(api, db, empty_work().await)
            .await
            .expect("state");

        let ingest = tokio::spawn(ingest_start(
            State(state.clone()),
            Json(IngestRequest {
                repo: Utf8PathBuf::from(hylla_config::source_root::test_package_dir_str()),
                artifact: ArtifactRef::new("hylla-fixture/parked", "main")
                    .expect("artifact")
                    .into(),
                version: "0.0.1".to_owned(),
                artifact_type: "code".to_owned(),
                prompt_profile: "code".to_owned(),
                ignore: Vec::new(),
            }),
        ));
        entered.notified().await;

        let save = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            model_settings_upsert(
                State(state.clone()),
                Query(ModelSettingWriteParams::default()),
                WireJson(ModelSettingWire {
                    algo_id: "summary".into(),
                    setting: model_setting("openrouter/z-ai/glm-5.3-flash"),
                    updated_at: 0,
                }),
            ),
        )
        .await;
        release.notify_one();
        let ingested = ingest.await.expect("ingest task");

        assert_eq!(
            save.expect("the save queued behind the ingest")
                .expect("save")
                .into_response()
                .status(),
            StatusCode::NO_CONTENT
        );
        // The settings.db declares no `code` prompt set, so the real port
        // refuses the ingest once released, before anything is read.
        assert!(
            matches!(ingested, Err(FeError::PromptProfile(_))),
            "the parked ingest must end with the port's own refusal: {ingested:?}"
        );
    }

    /// A `RouterState` over a REAL in-memory `settings.db` (seeded, so the
    /// `updated_at` donor exists) and a REAL in-memory corpus.
    async fn declaration_state() -> RouterState {
        let db = SettingsDb::open_in_memory().await.expect("open settings");
        db.seed_default_harness_profiles().await.expect("seed");
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(Arc::new(
            SqliteStorage::open_in_memory().await.expect("corpus"),
        )));
        RouterState::new(api, db, empty_work().await)
            .await
            .expect("state")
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
                    { "kind": "agent", "id": "a", "agent_type": "enrichment",
                      "prompt": { "group": "g", "node_type": "enrichment", "action": "summarize" },
                      "inputs": {} }
                ],
                "edges": []
            }
        })
    }

    /// The declaration gate, both directions in ONE observable: a VALID
    /// definition POSTed reads back through the OWN read route, and an INVALID
    /// one is refused with a status and a body naming the violating code AND
    /// path, storing nothing.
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
            "the definition did not survive the HTTP round trip"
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
            base_policy_ref: "researcher".to_owned(),
            upstream_command: "claude".to_owned(),
            // "b c" holds an embedded space: a join/split round trip would tear it.
            upstream_args: vec!["-p".to_owned(), "b c".to_owned()],
            upstream_env_names: vec!["SYNTHETIC_TOKEN_NAME".to_owned()],
            deny_set_ref: Some("claude-default".to_owned()),
            effort: None,
            updated_at: 0,
        }
    }

    /// An env element that is a VALUE rather than a NAME is refused over HTTP
    /// for the SAME reason the desktop refuses it: the response body carries
    /// the SHARED door's own rendered error, byte for byte, so the HTTP shim is
    /// proven to add no screen and no second vocabulary of its own. A
    /// status-and-shape check would pass a shim that grew a private look-alike
    /// refusal and then drifted from the IPC door.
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

    /// A route naming an undeclared harness profile is the caller's to fix: the
    /// store refuses it by name before the foreign key fires, so the answer is
    /// a 400 naming the profile, never a 500 driver fault, and nothing lands.
    #[tokio::test]
    async fn a_route_naming_an_undeclared_profile_is_a_bad_request() {
        let state = declaration_state().await;
        let refused = routes_set(
            State(state.clone()),
            WireJson(route_wire("enricher", "no-such-profile")),
        )
        .await
        .into_response();
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            body_text(refused).await,
            serde_json::json!({
                "error": "route names harness profile \"no-such-profile\", which is not declared"
            })
            .to_string()
        );
        let Json(after) = routes_list(State(state.clone())).await.expect("list");
        assert!(after.is_empty(), "a refused declaration must leave no row");
    }

    fn unknown_composite() -> WorkflowPersistError {
        WorkflowPersistError::Composite(CompositeError::UnknownComposite {
            reference: "review".into(),
            composite: "judge".into(),
            declared: vec![],
        })
    }

    fn composite_read_failure() -> WorkflowPersistError {
        WorkflowPersistError::Composite(CompositeError::Settings(SettingsError::CorruptRow(
            "workflow_composites unreadable".into(),
        )))
    }

    /// A `settings.db` failure UNDER composite resolution is storage, never the author's: 500.
    /// The unknown-composite control shares the arm's neighbours, so a map that made every
    /// composite error one status fails here.
    #[test]
    fn workflow_def_maps_a_composite_read_failure_to_500() {
        let status = |e| workflow_http_error(e).into_response().status();
        assert_eq!(
            status(composite_read_failure()),
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(status(unknown_composite()), StatusCode::BAD_REQUEST);
    }

    /// A broken stored composite row is the author's to fix: 400. A workflow row
    /// that no longer decodes is corruption: 500.
    #[test]
    fn a_broken_composite_row_is_400_and_a_corrupt_workflow_row_is_500() {
        let status = |e| workflow_http_error(e).into_response().status();
        let decode = serde_json::from_str::<u8>("null").expect_err("a decode error");
        let broken = WorkflowPersistError::Composite(CompositeError::StoredRow {
            name: "judge".into(),
            path: "/body/nodes/0/kind".into(),
            source: Box::new(CompositeError::Json(decode)),
        });
        assert_eq!(status(broken), StatusCode::BAD_REQUEST);

        let decode = serde_json::from_str::<u8>("null").expect_err("a decode error");
        let corrupt = WorkflowPersistError::CorruptDefinition {
            id: "wf".into(),
            path: "/graph/nodes/0/kind".into(),
            source: decode,
        };
        assert_eq!(status(corrupt), StatusCode::INTERNAL_SERVER_ERROR);
    }

    /// `POST /workflow_run` classifies a definition refusal exactly as `GET /workflow_def` does:
    /// the author's error is 400, a storage failure 500.
    #[test]
    fn workflow_run_maps_definition_errors_like_workflow_def() {
        let status = |e: WorkflowPersistError| {
            let run = WorkflowStartError::Run(Box::new(DeclaredRunError::from(e)));
            SettingsHttpError::from(run).into_response().status()
        };
        assert_eq!(status(unknown_composite()), StatusCode::BAD_REQUEST);
        assert_eq!(
            status(WorkflowPersistError::Invalid(vec![])),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            status(composite_read_failure()),
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(
            status(WorkflowPersistError::Settings(SettingsError::CorruptRow(
                "workflow_defs unreadable".into()
            ))),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }
}
