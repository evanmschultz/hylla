//! `settings.db` — Hylla's second database (distinct from the corpus
//! `hylla.db`): user settings, harness profiles, per GROUP × node-TYPE × ACTION
//! prompt templates, and workflow-definition envelopes (the declared harness
//! tuple, and a template registry with no generic fallback). The prompt
//! GROUP is the user-named, unbounded axis: `math`, `ts project`,
//! however many they want, keyed on [`ProfileName`].
//!
//! Deliberately a *direct* SQLite client, NOT the corpus `Storage` trait:
//! settings.db is single-implementation, has no versioned-graph / time-travel
//! semantics, and shares none of the ChangeSet write model — reusing the port
//! would be ceremony YAGNI forbids. The path is resolved by
//! `hylla-config` (sole path authority); this crate is handed a concrete file
//! path and owns only schema + typed CRUD over it.
//!
//! Layout:
//! - [`SettingsDb::open`] opens/creates the file and migrates to
//!   [`SCHEMA_VERSION`].
//! - [`Listing`] + cursor-drained list reads make no silent cap: default
//!   reads drain fully, an explicit `limit` reports truncation.
//! - Repos are inherent `impl SettingsDb` blocks per table (`settings`,
//!   `harness`, `prompt`, `granularity`, `workflow`, `event_log` modules).
//! - Secrets: a harness write refuses THREE declarations before serialization —
//!   the `env` MAP by variable NAME, an `env` table declared at any depth inside
//!   `mcp_seed` by variable NAME, and [`HarnessProfile::api_key_env_var`] by
//!   name SHAPE. What persists is a variable NAME whose value is read from the
//!   environment at spawn time. `argv` is the FOURTH case and carries no screen
//!   at all: it is stored exactly as declared, so a literal typed there is
//!   persisted in plaintext.

mod agent_hosts;
mod agent_name;
mod agent_records;
mod agent_types;
mod apns_devices;
mod archive_purge;
mod artifact_profile;
mod artifact_root;
mod artifact_type;
mod attachment_folders;
mod attachment_limits;
mod board_catchup;
mod board_claim;
mod board_control;
mod board_delivery;
mod board_embed;
mod board_embedding;
mod board_fresh_or_kept;
mod board_names;
mod board_queue;
mod board_recipients;
mod board_reply;
pub use board_reply::{BOARD_REPLY_KEY, BoardReply};
mod board_search;
pub use board_embedding::{BoardEmbeddingIdentity, BoardEmbeddingPublicationError};
mod board_sessions;
mod board_settled;
mod board_sync;
mod change_set;
mod composite;
mod concept_analogy;
mod db;
mod declared_runs;
mod enrich_claim;
mod enrich_kinds;
mod error;
mod event_log;
mod file_trust;
mod gate;
mod granularity;
mod harness;
mod key_shape;
mod labels;
mod lagom_assets;
mod launch_call;
pub mod launcher_arguments;
mod lsp;
mod lsp_session;
mod migrate;
mod node_type;
mod notices;
mod phone_link;
mod phone_link_addresses;
mod phone_link_network;
mod phone_link_removed;
mod phone_link_routes;
mod profile_name;
mod prompt;
mod prompt_group;
mod prompt_profile;
mod prompt_seed;
mod providers;
mod question_link;
mod repair;
mod retry;
mod routes;
mod seed;
mod session;
mod settings;
mod shipped_review;
mod skills;
mod skip_list;
mod start_rows;
mod terminal_sessions;
mod trust;
mod trust_request;
mod unit_rules;
mod unsent_uploads;
mod util;
mod vocab;
mod workbench;
mod workflow;

pub use agent_hosts::{
    AgentHost, AgentHostError, AgentHostMark, AgentHostSlot, AgentLiveness, AgentLostPass,
    HostLockIdentity, NameSave, TabHandoff,
};
pub use agent_name::{
    NameError, NamePattern, NamePatternError, NamingRule, NamingRuleError, SHORT_ID_ALPHABET,
    SHORT_ID_LEN, SHORT_ID_MAX_DRAWS, ShortId, ShortIdError, StoredNameError, readable_name,
    readable_name_from_stored, short_id, shown_name,
};
pub use agent_records::{AgentExit, AgentRecord, AgentState, NewAgentRecord};
pub use agent_types::{
    AgentTypeDeclaration, AgentTypeFreshOrKept, AgentTypeKey, AgentTypeRow, AgentTypeWrite,
    WhenCutOff,
};
pub use apns_devices::{APNS_DEVICE_KEY_PREFIX, ApnsDevice, ApnsDeviceError, ApnsEnvironment};
pub use archive_purge::{
    ARCHIVE_PURGE_KEY, ArchiveKeepRule, ArchivePurgeDeclaration, shipped_archive_purge,
};
pub use artifact_profile::{ARTIFACT_PROMPT_PROFILE_KEY_PREFIX, artifact_prompt_profile_key};
pub use artifact_type::{
    ArtifactType, ArtifactTypeError, ArtifactTypeSeed, shipped_artifact_types,
};
pub use attachment_folders::{
    ATTACHMENT_FOLDER_DEFAULT_KEY, ATTACHMENT_FOLDER_PROJECT_PREFIX, AttachmentFolderDefault,
    OPEN_PROJECT_KEY, attachment_folder_key, shipped_attachment_folder_default,
};
pub use attachment_limits::{ATTACHMENT_LIMITS_KEY, AttachmentLimits, shipped_attachment_limits};
pub use board_catchup::{BOARD_CATCHUP_KEY, BoardCatchupSettings, shipped_board_catchup};
pub use board_claim::{
    BoardNameClaim, BoardNameClaimError, BoardNameHolder, BoardNameRemoveError, claim_board_name,
    claim_living_agent_name, claim_living_board_name, remove_board_name,
    remove_free_living_board_identity,
};
pub use board_control::{
    ArchivedLane, BOARD_ARCHIVED_LANE_KEY, BOARD_SUB_CARDS_KEY, BoardColourDecl,
    BoardColumnColourSeedReport, BoardTagDecl, BoardTags, ESCALATION_ENTRY_LABEL, SubCards,
    shown_column,
};
pub use board_delivery::{
    BOARD_DELIVERY_KEY, BoardDeliverySettings, BoardDeliveryState, BoardDeliveryToken,
    shipped_board_delivery,
};
pub use board_embed::{BOARD_EMBED_KEY, BoardEmbedSettings, shipped_board_embed};
pub use board_fresh_or_kept::{
    BOARD_FRESH_OR_KEPT_KEY, BoardFreshOrKept, FreshOrKept, shipped_board_fresh_or_kept,
};
pub use board_names::{
    BOARD_ALIASES_KEY, BOARD_AUTHOR_KEY_PREFIX, BOARD_IDENTITY_KEY_PREFIX, BoardAliases,
    BoardIdentity, BoardNames, HeldBindError, shipped_board_aliases,
};
pub use board_queue::{
    BOARD_QUEUE_KEY, BoardQueue, HoldsBy, QueueState, QueueStateMeans, QueueTrigger,
    shipped_board_queue,
};
pub use board_recipients::{BOARD_RECIPIENTS_KEY, BoardRecipients, shipped_board_recipients};
pub use board_search::{
    BOARD_SEARCH_KEY, BoardSearchChange, BoardSearchSettings, shipped_board_search,
};
pub use board_sessions::{BOARD_SESSIONS_KEY, BoardSessions, shipped_board_sessions};
pub use board_settled::{BOARD_SETTLED_KEY, BoardSettled, shipped_board_settled};
pub use board_sync::{BOARD_SYNC_KEY, BoardSync, shipped_board_sync};
pub use change_set::{
    DecidedRequest, RowChange, ScratchCopy, SettingsChangeSet, SettingsDecision, ShownChange,
    SqlRow, SqlValue,
};
pub use composite::{COMPOSITE_SEED_SET, CompositeRow, CompositeSeedReport};
pub use declared_runs::{DeclaredRun, DeclaredRunRow};
pub use enrich_claim::{
    ClaimCaller, ENRICHMENT_CLAIM_POLICY_KEY, EnrichmentClaim, EnrichmentClaimPolicy,
    InvalidClaimCaller, shipped_enrichment_claim_policy,
};
pub use enrich_kinds::{
    ENRICHMENT_KIND_RULES_KEY, EnrichmentKindRules, shipped_enrichment_kind_rules,
};
pub(crate) use error::SealDriverError;
pub use error::{BackendError, SettingsError};
pub use event_log::{EventRow, MarkedEvent};
pub use file_trust::{FileDecision, FileTrust};
pub use gate::{GateOpen, GateRow, GateStatus, ReplayBinding};
pub use granularity::{GranularityError, NodeTypeGranularity};
pub use harness::{
    ApiAuthMode, HarnessProfile, MODEL_PLACEHOLDER, OutputMode, PROFILE_SEED_SET,
    SEED_HARNESS_PROFILES, shipped_harness_profiles,
};
pub use hylla_sqlite::LockPolicy;
pub use hylla_sqlite::admission::AdmissionError;
use hylla_sqlite::contention::RetryCounters;
pub use hylla_sqlite::contention::RetrySnapshot;
pub use key_shape::KeyRule;
pub use labels::{
    ATTACHMENT_LIMIT_NAME, ChangeWords, FieldLabel, SETTING_LABELS, SettingLabel, SettingsTab,
    ValueWords, app_json as setting_labels_app_json, bytes_words, days_words, setting_words,
    settings_key_words,
};
pub use lagom_assets::{
    AssetListing, AssetOrigin, CorruptAsset, DENY_SET_PREFIX, DenySetDocument, DenySetEntry,
    FLOOR_ENV_SWITCH_ON, FLOOR_ENV_SWITCHES, LAGOM_POLICY_PREFIX, LagomAsset, LagomPolicyEntry,
    ShippedDenySet, ShippedLagomPolicy, parse_deny_set, parse_lagom_policy, shipped_deny_sets,
    shipped_lagom_policies, shipped_names,
};
pub use launch_call::{
    CallEditError, CallLayout, CallSave, CallSaveError, CallSaved, KeptCall, LaunchCall, LineEdits,
    PlaceStamp, SaveAsk, SavedRow,
};
pub use lsp::{
    InvalidLspDeclaration, LspCandidate, LspDeclaration, LspDeclareOutcome,
    LspMissingExecutablePattern, LspProjects, LspQueryBounds, LspReadyFailure, LspReadyMode,
    LspReadySignal, LspServer, LspWorkspace, shipped_lsp_declarations,
};
pub use lsp_session::{
    LSP_SESSION_BOUNDS_KEY, LSP_SESSION_POOL_KEY, LspSessionBounds, LspSessionPoolPolicy,
    shipped_lsp_session_bounds, shipped_lsp_session_pool,
};
pub use migrate::SCHEMA_VERSION;
pub use node_type::{NODE_TYPE_KEY_PREFIX, node_type_key};
pub use notices::{
    DeviceNotices, NOTICE_READ_SYNC_KEY, NOTICES_KEY, NoticeKind, NoticeReadSync, Notices,
    shipped_notice_read_sync, shipped_notices,
};
pub use phone_link::{
    ANSWER_HEAD_BYTES, FullAppFollow, InvalidPhoneLink, PHONE_LINK_KEY, PhoneLink, PhoneLinkError,
    PhoneLinkTuning, RouteClaim, TailscaleLookup, VIEW_AND_TYPE, full_app_missing,
    is_unspecified_host, shipped_full_app_commands, shipped_phone_link, shipped_suggested_port,
    shipped_tailscale_lookup,
};
pub use phone_link_addresses::{
    AddressOrder, AddressPreference, PHONE_LINK_ADDRESS_ORDER_KEY, shipped_address_order,
};
pub use phone_link_network::{NetworkCheck, PHONE_LINK_NETWORK_CHECK_KEY, shipped_network_check};
pub use phone_link_removed::{PHONE_LINK_REMOVED_KEY, RemovedDevices};
pub use phone_link_routes::{
    InvalidRoutes, PHONE_LINK_ROUTES_KEY, PhoneLinkRoutes, Route, RoutesError,
    shipped_phone_link_routes,
};
pub use profile_name::{DEFAULT_PROFILE, ProfileName, ProfileNameError};
pub use prompt::PromptTemplate;
pub use prompt_group::{
    GroupCreateError, GroupDeleteError, PromptGroup, PromptGroupError, ReferencingTemplate,
};
pub use prompt_profile::{
    BodyOverlap, Description, DescriptionError, ProfileClash, PromptProfile, PromptProfileError,
};
pub use prompt_seed::{
    BodySeed, ComponentSeed, ProfileSeed, PromptSeedReport, ShippedPromptLayer, SkippedBody,
    SkippedProfile,
};
pub use providers::{ProviderEntry, ProviderRowFault, ProviderSettingError};
pub use question_link::{QUESTION_LINK_KEY, QuestionLink, shipped_question_link};
pub use repair::{BrokenRow, import_toml_command, sh_quote};
pub use retry::{OpenLockBudget, declared_lock_policy};
pub use routes::{AgentRouteRow, HYLLA_PLACEHOLDER, shipped_agent_routes};
pub use seed::{ShippedDifference, ShippedSeedReport, kept_edit_warning, shipped_row_id};
pub use session::SessionBind;
pub use settings::SettingEntry;
pub use skills::UsageSkill;
pub use skip_list::SkipListReadError;
pub use start_rows::{
    AgentTypeStartLine, AgentTypeStartLineError, CallRow, CallRowWord, LineSource, LineWord,
    ProfileFault, ProfileFaultKind, ProjectRowsForgotten, REPO_FILE, RepoFileError, RepoRows,
    RowHome, START_COMPONENT_KEY_PREFIX, START_PROFILE_KEY_PREFIX, StartComponent, StartEntry,
    StartPart, StartProfile, StartRowDeclared, StartRowDeleteError, StartRowSet, StartRowsError,
    StartRowsHeldBack, StartRowsSeed, StartScope, StartWord, TakenOut, settings_key_shown,
};
pub use terminal_sessions::{
    TERMINAL_SESSIONS_KEY, TerminalSessionBounds, shipped_terminal_sessions,
};
pub use trust::{Acquired, TrustBinding, TrustDecision, TrustKind, TrustedPath};
pub use trust_request::TrustRequest;
pub use unit_rules::{IngestSeedReport, shipped_language_requirements, shipped_unit_rules};
pub use unsent_uploads::{
    UNSENT_UPLOAD_KEEP_KEY, UnsentUpload, UnsentUploadKeep, is_send_key, shipped_unsent_upload_keep,
};
pub use util::{Listing, rfc3339_instant};
pub use vocab::{BoardColumnDecl, EventNameDecl};
pub use workbench::{
    InvalidWorkbench, WORKBENCH_KEY, WORKBENCH_VERSION, WorkbenchActive, WorkbenchError,
    WorkbenchLayout, WorkbenchRegions, WorkbenchSide,
};
pub use workflow::WorkflowDef;

/// The SINGLE canonical `settings.db` key prefix for a per-algo model-tiering
/// row (`models.<algo_id>`), shared by EVERY surface that reads/writes model
/// settings: the orch `hylla_settings_model_*` MCP tools, the Tauri
/// `hylla_model_settings_*` commands, and the devserver HTTP shim.
///
/// WHY here (not per-surface): a divergent prefix (`models.` in MCP vs
/// `model_settings.` in the FE/devserver) makes ONE algorithm TWO truths — FE
/// writes invisible to MCP and vice-versa. Owning the prefix + builder in this
/// crate gives a model setting EXACTLY ONE storage key, derivable only from
/// [`model_setting_key`]. Canonical `models.` matches the config cascade's
/// `models.<algo_id>` grouping, so a settings.db row flattens straight onto the
/// keypath `resolve_algo_model` reads.
pub const MODEL_SETTING_PREFIX: &str = hylla_config::MODEL_ROW_PREFIX;

/// Builds the canonical `settings.db` key for `algo_id`'s model setting.
///
/// `algo_id` MUST be a canonical `[a-z0-9_]` segment (gated upstream by
/// `hylla_config::AlgoModelSetting::validate` → `validate_algo_id`), so the key
/// carries exactly one `.` and [`strip_model_setting_prefix`] inverts it
/// losslessly. The ONLY sanctioned way any surface names a model row.
#[must_use]
pub fn model_setting_key(algo_id: &str) -> String {
    format!("{MODEL_SETTING_PREFIX}{algo_id}")
}

/// Recovers `algo_id` from a canonical model-setting key, or `None` for any
/// other settings row (list projections skip non-model keys). Exact inverse of
/// [`model_setting_key`] — the shared read-side helper so no surface hand-rolls
/// a divergent strip.
#[must_use]
pub fn strip_model_setting_prefix(key: &str) -> Option<&str> {
    key.strip_prefix(MODEL_SETTING_PREFIX)
}

/// The SINGLE canonical `settings.db` key prefix for one provider-endpoint row
/// (`providers.<provider_id>`), for the same reason [`MODEL_SETTING_PREFIX`]
/// exists: a model row names a provider, so the two namespaces must be the same
/// pair of words the config cascade uses or one surface's endpoint is another
/// surface's missing key.
pub const PROVIDER_SETTING_PREFIX: &str = hylla_config::PROVIDER_ROW_PREFIX;

/// Builds the canonical `settings.db` key for `provider_id`'s endpoint row.
///
/// `provider_id` MUST be a canonical `[a-z0-9_]` segment (gated upstream by
/// `hylla_config::ProviderSetting::validate` → `ProviderRef::parse`), so the key
/// carries exactly one `.` and [`strip_provider_setting_prefix`] inverts it.
#[must_use]
pub fn provider_setting_key(provider_id: &str) -> String {
    format!("{PROVIDER_SETTING_PREFIX}{provider_id}")
}

/// Recovers `provider_id` from a canonical provider key, or `None` for any
/// other settings row. Exact inverse of [`provider_setting_key`].
#[must_use]
pub fn strip_provider_setting_prefix(key: &str) -> Option<&str> {
    key.strip_prefix(PROVIDER_SETTING_PREFIX)
}

use camino::Utf8Path;

use crate::db::Connection;

/// Handle to an open `settings.db`. Wraps one write connection, shared by every
/// clone, on which one operation runs at a time: a transaction begins and ends
/// inside one operation, so two callers of one handle never meet inside one.
/// A file in WAL also gets a query-only reader for pure reads, so a write that
/// waits on another process's lock does not hold those reads up.
#[derive(Clone)]
pub struct SettingsDb {
    conn: Box<Connection>,
    /// The declared `storage.write.*` budget this handle was opened under, for
    /// a read that must outlast a rival's lock rather than report it as a
    /// fault. `None` for a handle opened without a declaration.
    lock_budget: Option<OpenLockBudget>,
    /// Enrichment claim, release, holder and policy-query observations only.
    enrichment_claim_retry_counters: RetryCounters,
}

/// A change token comparable only on one settings handle or its clones.
///
/// File commits from other connections and writes through this handle each
/// invalidate it, including a write that restores the previous value.
///
/// A handle with a reader samples only the reader's `data_version`: the reader
/// is a connection apart from the one this handle writes on, so this handle's
/// commits move it as other connections' do. A handle without one samples its
/// only connection, whose `data_version` misses its own commits, so it adds
/// that connection's `total_changes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingsChangeToken {
    data_version: i64,
    total_changes: u64,
}

impl SettingsDb {
    /// Samples external commits and this handle's writes in one connection turn,
    /// on the reader when the handle has one, so a sample never waits behind a
    /// write of this handle that waits on a rival's lock. Callers sample before
    /// their reads and keep the token only after success, so a write that races
    /// a read remains visible on the next sample.
    ///
    /// # Errors
    /// [`SettingsError::LockRetryExhausted`] when a rival's lock outlasts the
    /// shared retry budget; other SQLite failures surface without retry.
    pub async fn change_token(&self) -> Result<SettingsChangeToken, SettingsError> {
        self.change_token_observed(|_| ()).await
    }

    async fn change_token_observed<OnRetry>(
        &self,
        on_retry: OnRetry,
    ) -> Result<SettingsChangeToken, SettingsError>
    where
        OnRetry: FnMut(u32) + Send + 'static,
    {
        if self.conn.has_reader() {
            return self
                .conn
                .with_read(move |conn| {
                    retry::run_in_turn_with_lock_retry(
                        || {
                            Ok(SettingsChangeToken {
                                data_version: conn.pragma_query_value(
                                    None,
                                    "data_version",
                                    |row| row.get(0),
                                )?,
                                // The reader is not the connection this handle
                                // writes on, so its `data_version` already moves
                                // on this handle's commits. The writer's count
                                // is behind the writer's turn, which a waiting
                                // write holds, so it is not read here.
                                total_changes: 0,
                            })
                        },
                        on_retry,
                    )
                })
                .await;
        }
        self.conn
            .with_conn(move |conn| {
                // Both counters belong to one turn, including a fresh sample
                // after a refusal. No partial token can leave the retry budget.
                retry::run_in_turn_with_lock_retry(
                    || {
                        Ok(SettingsChangeToken {
                            data_version: conn
                                .pragma_query_value(None, "data_version", |row| row.get(0))?,
                            total_changes: conn.total_changes(),
                        })
                    },
                    on_retry,
                )
            })
            .await
    }

    /// Opens (creating if absent) the `settings.db` at `path`, migrates it up
    /// to [`SCHEMA_VERSION`], then puts it in WAL. Idempotent across re-opens:
    /// an already-current file keeps its schema; a file newer than this build
    /// fails loudly ([`SettingsError::UnsupportedSchemaVersion`]).
    ///
    /// WAL comes after the migration so that the v10 step, which erases secret
    /// bytes, runs under the rollback journal, where `secure_delete` zeroes
    /// them in the main file at once (see `migrate::migrate_file`).
    ///
    /// # Errors
    /// Driver failures opening the file, any migration failure (including
    /// an unsupported on-disk schema version), or
    /// [`SettingsError::WriteAheadLogUnavailable`].
    pub async fn open(path: impl AsRef<Utf8Path>) -> Result<Self, SettingsError> {
        let mut conn = Connection::open(path.as_ref().as_std_path()).await.seal()?;
        migrate::migrate_file(&conn).await?;
        conn.attach_reader(path.as_ref().as_std_path(), None)
            .await
            .seal()?;
        Ok(Self {
            conn: Box::new(conn),
            lock_budget: None,
            enrichment_claim_retry_counters: RetryCounters::default(),
        })
    }

    /// [`SettingsDb::open`] for a file another process may hold: the whole open
    /// — pragma preamble, version read, pending migrations — is re-run while a
    /// rival's busy/locked refusal persists, within the DECLARED `budget`.
    ///
    /// The production door. The CLI, the desktop app, the MCP server and the
    /// devserver all open one `settings.db`, so a second process meeting a
    /// first one's write is ordinary, not a fault.
    ///
    /// # Errors
    /// [`SettingsError::OpenLockContended`] naming the budget spent when the
    /// lock outlasts it; any other failure unretried, as [`SettingsDb::open`].
    pub async fn open_with_lock_budget(
        path: impl AsRef<Utf8Path>,
        budget: OpenLockBudget,
    ) -> Result<Self, SettingsError> {
        Self::open_with_lock_budget_on(path, budget, &retry::WallClock::start()).await
    }

    /// [`SettingsDb::open_with_lock_budget`] paced by `clock`.
    pub(crate) async fn open_with_lock_budget_on(
        path: impl AsRef<Utf8Path>,
        budget: OpenLockBudget,
        clock: &impl retry::OpenClock,
    ) -> Result<Self, SettingsError> {
        // A fresh connection per attempt, so no attempt inherits the state a
        // refused one left on its connection.
        // SQLite's own wait during the open is the budget's pause after this
        // attempt, not the declared in-statement wait. It applies per
        // statement and an attempt runs several, so one attempt can hold its
        // blocking thread for more than one pause; the declared wait would
        // stretch that further, `max_attempts` times over.
        let path = path.as_ref().as_std_path();
        let mut conn = Self::open_migrated_connection(path, budget, clock, false).await?;
        // Before the declared wait, so the reader takes it too.
        conn.attach_reader(path, None).await.seal()?;
        conn.busy_timeout(budget.busy_timeout()).await.seal()?;
        Ok(Self {
            conn: Box::new(conn),
            lock_budget: Some(budget),
            enrichment_claim_retry_counters: RetryCounters::default(),
        })
    }

    async fn open_migrated_connection(
        path: &std::path::Path,
        budget: OpenLockBudget,
        clock: &impl retry::OpenClock,
        existing_only: bool,
    ) -> Result<Connection, SettingsError> {
        retry::open_while_progressing(clock, &budget, |pause| async move {
            let conn = if existing_only {
                Connection::open_existing(path).await
            } else {
                Connection::open(path).await
            }
            .seal()
            .map_err(|e| (e, None))?;
            conn.busy_timeout(pause)
                .await
                .seal()
                .map_err(|e| (e, None))?;
            if let Err(err) = migrate::migrate_file(&conn).await {
                let version = if retry::open_lock_code(&err).is_some() {
                    conn.with_conn(migrate::user_version).await.ok()
                } else {
                    None
                };
                return Err((err, version));
            }
            Ok(conn)
        })
        .await
    }

    /// [`SettingsDb::open_with_lock_budget`] for a caller that must never make the file: a
    /// `settings.db` that is not at `path` is refused, on the first attempt and on every retry,
    /// and nothing is left at `path`. A file that is there is migrated as any open migrates it.
    ///
    /// # Errors
    /// As [`SettingsDb::open_with_lock_budget`]; a missing file is the driver's refusal of the
    /// open.
    pub async fn open_existing_with_lock_budget(
        path: impl AsRef<Utf8Path>,
        budget: OpenLockBudget,
    ) -> Result<Self, SettingsError> {
        let path = path.as_ref().as_std_path();
        let mut conn =
            Self::open_migrated_connection(path, budget, &retry::WallClock::start(), true).await?;
        conn.attach_existing_reader(path).await.seal()?;
        conn.busy_timeout(budget.busy_timeout()).await.seal()?;
        Ok(Self {
            conn: Box::new(conn),
            lock_budget: Some(budget),
            enrichment_claim_retry_counters: RetryCounters::default(),
        })
    }

    /// [`SettingsDb::open_with_lock_budget`] that leaves the file in the
    /// rollback journal, for tests only.
    ///
    /// WAL readers do not block on a rival's lock, but the lock-error paths
    /// stay reachable through any lock error, so a test forces one on a file
    /// where a rival's EXCLUSIVE lock refuses readers.
    ///
    /// # Errors
    /// As [`SettingsDb::open_with_lock_budget`], less the WAL switch.
    ///
    /// # Panics
    /// When the file is not in the rollback journal, since a test built on it
    /// would then prove nothing.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub async fn open_rollback_journal_with_lock_budget(
        path: impl AsRef<Utf8Path>,
        budget: OpenLockBudget,
    ) -> Result<Self, SettingsError> {
        let path = path.as_ref().as_std_path();
        let conn = retry::open_with_lock_budget(&budget, |pause| async move {
            let conn = Connection::open(path).await.seal()?;
            conn.busy_timeout(pause).await.seal()?;
            migrate::migrate(&conn).await?;
            Ok(conn)
        })
        .await?;
        conn.busy_timeout(budget.busy_timeout()).await.seal()?;
        let mode: String = conn
            .with_conn(|conn| {
                conn.query_row("PRAGMA journal_mode", (), |row| row.get(0))
                    .map_err(|e| SettingsError::CorruptRow(e.to_string()))
            })
            .await?;
        assert_eq!(mode, "delete", "a rollback-journal test file is in {mode}");
        Ok(Self {
            conn: Box::new(conn),
            lock_budget: Some(budget),
            enrichment_claim_retry_counters: RetryCounters::default(),
        })
    }

    /// Opens and migrates under an explicit data-root authority, then puts the
    /// file in WAL, as [`Self::open_with_lock_budget`] does.
    ///
    /// One accepted operation covers every SQL retry and setup turn. The idle
    /// handle keeps only the root binding; later calls acquire their own permits.
    ///
    /// # Errors
    /// [`SettingsError::Admission`] before opening when the root refuses work
    /// or a supplied token belongs to another root. SQL failures follow
    /// [`Self::open_with_lock_budget`], without retrying admission failures.
    pub async fn open_admitted(
        path: impl AsRef<Utf8Path>,
        budget: OpenLockBudget,
        root: hylla_sqlite::admission::RootAdmission,
        wait: std::time::Duration,
        retry: std::time::Duration,
        permit: Option<&hylla_sqlite::admission::OperationPermit>,
    ) -> Result<Self, SettingsError> {
        let accepted = match permit {
            Some(permit) => root.nested(permit)?,
            None => root.operation(wait, retry).await?,
        };
        let path = path.as_ref().as_std_path();
        let mut conn = retry::open_with_lock_budget(&budget, |pause| {
            let root = root.clone();
            let accepted = accepted.clone();
            async move {
                let conn = Connection::open_admitted(path, root, wait, retry, &accepted)
                    .await
                    .seal()?;
                conn.busy_timeout(pause).await.seal()?;
                // Inside the attempt and under the accepted permit: the switch
                // to WAL needs the file alone, so a rival's lock spends the
                // declared budget like the rest of the open.
                migrate::migrate_file(&conn).await?;
                Ok(conn)
            }
        })
        .await?;
        // Under the accepted permit and before the declared wait, so the
        // reader joins the root and takes the wait too.
        conn.attach_reader(path, Some((root, wait, retry)))
            .await
            .seal()?;
        conn.busy_timeout(budget.busy_timeout()).await.seal()?;
        conn.finish_open();
        Ok(Self {
            conn: Box::new(conn),
            lock_budget: Some(budget),
            enrichment_claim_retry_counters: RetryCounters::default(),
        })
    }

    fn scoped_admission(
        &self,
        permit: &hylla_sqlite::admission::OperationPermit,
    ) -> Result<Self, SettingsError> {
        Ok(Self {
            conn: Box::new(
                self.conn
                    .scoped_admission(permit)
                    .map_err(SettingsError::from_fault)?,
            ),
            lock_budget: self.lock_budget,
            enrichment_claim_retry_counters: self.enrichment_claim_retry_counters.clone(),
        })
    }

    /// Opens a purely in-memory `settings.db` (test substrate; nothing survives
    /// drop). Runs the same migrations as [`SettingsDb::open`].
    ///
    /// # Errors
    /// Driver or migration failures.
    pub async fn open_in_memory() -> Result<Self, SettingsError> {
        let conn = Connection::open_in_memory().await.seal()?;
        migrate::migrate(&conn).await?;
        Ok(Self {
            conn: Box::new(conn),
            lock_budget: None,
            enrichment_claim_retry_counters: RetryCounters::default(),
        })
    }

    /// Legacy fixtures need the pre-command schema before they rewind older fields.
    #[cfg(test)]
    pub(crate) async fn open_before_command_step(path: &Utf8Path) -> Result<Self, SettingsError> {
        let conn = Connection::open(path.as_std_path()).await.seal()?;
        migrate::before_command_step(&conn).await?;
        Ok(Self::over(conn))
    }

    #[cfg(test)]
    pub(crate) async fn memory_before_command_step() -> Result<Self, SettingsError> {
        let conn = Connection::open_in_memory().await.seal()?;
        migrate::before_command_step(&conn).await?;
        Ok(Self::over(conn))
    }

    /// A handle over `conn`, which is already at [`SCHEMA_VERSION`].
    pub(crate) fn over(conn: Connection) -> Self {
        Self {
            conn: Box::new(conn),
            lock_budget: None,
            enrichment_claim_retry_counters: RetryCounters::default(),
        }
    }

    /// Cumulative enrichment claim, release, holder and policy-query retries.
    ///
    /// This is not a database-wide count: opens, migrations and other settings
    /// operations are excluded, as are SQLite's internal busy waits. Clones share
    /// counts; independently opened handles do not. Concurrent snapshots are not
    /// one atomic sample.
    #[must_use]
    pub fn lock_retry_snapshot(&self) -> RetrySnapshot {
        self.enrichment_claim_retry_counters.snapshot()
    }

    /// Cumulative dispatches through the settings connection's query and read
    /// routes. Excludes raw `with_conn` and `with_read` SQL, plain writes and
    /// change-token probes. Clones share counts; independent opens do not.
    /// Saturates at `u64::MAX`.
    #[must_use]
    pub fn connection_query_count(&self) -> u64 {
        self.conn.query_count()
    }

    /// Borrows the underlying connection (crate-internal repo modules only).
    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }

    pub(crate) fn lock_budget(&self) -> Option<&OpenLockBudget> {
        self.lock_budget.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn journal_mode(db: &SettingsDb) -> String {
        db.conn()
            .with_conn(|conn| {
                conn.query_row("PRAGMA journal_mode", (), |row| row.get(0))
                    .map_err(|e| SettingsError::CorruptRow(e.to_string()))
            })
            .await
            .expect("journal mode")
    }

    /// It fails when the open for a file that must be there makes a missing one, or refuses one
    /// that is there.
    #[tokio::test]
    async fn the_open_of_an_existing_file_never_makes_one() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let budget = || {
            OpenLockBudget::new(
                std::num::NonZeroU32::new(3).expect("nonzero"),
                std::time::Duration::from_millis(5),
                std::time::Duration::from_millis(10),
            )
        };
        assert!(
            SettingsDb::open_existing_with_lock_budget(&path, budget())
                .await
                .is_err(),
            "a missing file was opened"
        );
        assert!(!path.as_std_path().exists(), "the open made the file");
        let made: Vec<_> = std::fs::read_dir(dir.path()).expect("entries").collect();
        assert!(made.is_empty(), "the open left {made:?}");

        drop(SettingsDb::open(&path).await.expect("make the file"));
        let again = SettingsDb::open_existing_with_lock_budget(&path, budget())
            .await
            .expect("a file that is there opens");
        assert_eq!(journal_mode(&again).await, "wal");
    }

    /// Both file doors leave `settings.db` in WAL, and the mode is the file's:
    /// a plain connection opened afterwards reads it too.
    #[tokio::test]
    async fn every_file_open_puts_settings_db_in_wal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let plain = SettingsDb::open(&path).await.expect("open");
        assert_eq!(journal_mode(&plain).await, "wal");
        let other = camino::Utf8PathBuf::from_path_buf(dir.path().join("other.db")).expect("utf8");
        let budgeted = SettingsDb::open_with_lock_budget(
            &other,
            OpenLockBudget::new(
                std::num::NonZeroU32::new(3).expect("nonzero"),
                std::time::Duration::from_millis(5),
                std::time::Duration::from_millis(10),
            ),
        )
        .await
        .expect("open with a budget");
        assert_eq!(journal_mode(&budgeted).await, "wal");
        let raw = rusqlite::Connection::open(path.as_std_path()).expect("plain connection");
        let mode: String = raw
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .expect("journal mode");
        assert_eq!(mode, "wal", "the mode is stored in the file");
    }

    /// A current file that is still in the rollback journal is switched by the
    /// public open, though no step is due.
    #[tokio::test]
    async fn a_current_file_in_the_rollback_journal_is_switched_to_wal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        drop(SettingsDb::open(&path).await.expect("create"));
        let mode = |sql: &str| -> String {
            rusqlite::Connection::open(path.as_std_path())
                .expect("a plain connection")
                .query_row(sql, (), |row| row.get(0))
                .expect("journal mode")
        };
        assert_eq!(mode("PRAGMA journal_mode = DELETE"), "delete");

        let db = SettingsDb::open(&path).await.expect("open");

        // What a caller sees of the mode: a rival holding the file exclusively
        // refuses a read under the rollback journal, and does not under WAL.
        let rival = rusqlite::Connection::open(path.as_std_path()).expect("a rival");
        rival
            .execute_batch("BEGIN EXCLUSIVE")
            .expect("take the file");
        assert!(
            db.phone_link()
                .await
                .expect("a read beside the rival")
                .is_none(),
            "a fresh file holds no phone link"
        );
        rival.execute_batch("ROLLBACK").expect("release the file");
        assert_eq!(journal_mode(&db).await, "wal");
        assert_eq!(mode("PRAGMA journal_mode"), "wal");
    }

    /// A current file already in WAL is opened by reads alone: a rival's write
    /// lock, held for the whole open, does not refuse an open that never waits.
    #[tokio::test]
    async fn a_current_wal_file_opens_while_a_rival_holds_the_write_lock() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        drop(SettingsDb::open(&path).await.expect("create"));
        let holder = rusqlite::Connection::open(path.as_std_path()).expect("second handle");
        holder
            .execute_batch("BEGIN IMMEDIATE")
            .expect("take the write lock");

        let db = SettingsDb::open(&path)
            .await
            .expect("a current file needs no write lock to open");

        assert_eq!(journal_mode(&db).await, "wal");
        holder.execute_batch("ROLLBACK").expect("release the lock");
    }

    /// The read-back is load-bearing: a database that cannot run WAL answers
    /// its old mode, and that is refused. An in-memory database is one; a file
    /// is the control.
    #[tokio::test]
    async fn a_database_that_cannot_run_wal_is_refused_by_name() {
        let memory = crate::db::Connection::open_in_memory()
            .await
            .expect("memory");
        let refused = memory.with_conn(migrate::enable_wal).await;
        assert!(
            matches!(
                &refused,
                Err(SettingsError::WriteAheadLogUnavailable { observed }) if observed == "memory"
            ),
            "{refused:?}"
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let file = crate::db::Connection::open(dir.path().join("settings.db"))
            .await
            .expect("file");
        file.with_conn(migrate::enable_wal)
            .await
            .expect("a file takes WAL");
    }

    /// The property WAL is here for: a rival holding `settings.db`'s strongest
    /// lock mid-write never holds up a read. The read answers at once with the
    /// last committed value, and sees the rival's value once it commits.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_read_answers_at_once_while_a_rival_holds_an_exclusive_write() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = SettingsDb::open(&path).await.expect("open");
        db.setting_set("k", &serde_json::json!(1))
            .await
            .expect("seed");
        let rival = rusqlite::Connection::open(path.as_std_path()).expect("rival");
        rival
            .execute_batch("BEGIN EXCLUSIVE; UPDATE settings SET value = '2' WHERE key = 'k'")
            .expect("the rival writes under its exclusive lock");

        let started = std::time::Instant::now();
        let read = tokio::time::timeout(std::time::Duration::from_secs(5), db.setting_get("k"))
            .await
            .expect("the read must not hang");
        let took = started.elapsed();
        assert_eq!(
            read.expect("read").map(|e| e.value),
            Some(serde_json::json!(1)),
            "the last committed value"
        );
        assert!(
            took < std::time::Duration::from_millis(500),
            "the read waited {took:?} on the rival's write"
        );

        rival.execute_batch("COMMIT").expect("the rival commits");
        assert_eq!(
            db.setting_get("k").await.expect("read").map(|e| e.value),
            Some(serde_json::json!(2)),
            "the rival's commit is seen"
        );
    }

    mod real_wait {
        use super::*;

        /// A token sample a rival's lock refuses for the whole budget is the typed
        /// eight-attempt exhaustion, never a backend fault. Made real on a
        /// rollback-journal file, where a rival's EXCLUSIVE refuses readers; the
        /// control read on a third connection proves the refusal is the lock.
        #[tokio::test]
        async fn change_token_under_a_held_exclusive_lock_exhausts_the_shared_budget() {
            use rusqlite::{ErrorCode, TransactionBehavior};

            let (dir, db, _other) = crate::retry::contention::open_rollback_journal_pair().await;
            db.conn()
                .busy_timeout(std::time::Duration::ZERO)
                .await
                .expect("no driver lock wait");
            db.change_token().await.expect("unlocked token control");
            let path = dir.path().join("settings.db");
            let mut holder = rusqlite::Connection::open(&path).expect("lock holder");
            holder
                .busy_timeout(std::time::Duration::ZERO)
                .expect("no holder wait");
            let control = rusqlite::Connection::open(&path).expect("reader control");
            control
                .busy_timeout(std::time::Duration::ZERO)
                .expect("no control wait");
            let count = |conn: &rusqlite::Connection| {
                conn.query_row("SELECT count(*) FROM sqlite_schema", [], |row| {
                    row.get::<_, i64>(0)
                })
            };
            count(&control).expect("control reader succeeds before the lock");

            let transaction = holder
                .transaction_with_behavior(TransactionBehavior::Exclusive)
                .expect("hold BEGIN EXCLUSIVE until the token sample completes");
            let refusal = count(&control).expect_err("the held lock must refuse another reader");
            assert!(
                matches!(
                    &refusal,
                    rusqlite::Error::SqliteFailure(code, _)
                        if matches!(code.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
                ),
                "the control must fail from lock contention, got {refusal:?}"
            );

            let outcome = db.change_token().await;
            transaction.rollback().expect("release the lock");
            db.change_token()
                .await
                .expect("token works after lock release");
            assert!(
                matches!(
                    outcome,
                    Err(SettingsError::LockRetryExhausted {
                        attempts: 8,
                        primary_code: 5 | 6,
                    })
                ),
                "{outcome:?}"
            );
        }

        #[tokio::test]
        async fn change_token_retries_after_an_actual_refusal_and_samples_the_released_commit() {
            use std::sync::Arc;
            use std::sync::atomic::{AtomicU32, Ordering};

            // A rollback-journal file: in the WAL every open sets, a writer never
            // refuses this read, so only this file makes the refusal real.
            let (dir, db, _other) = crate::retry::contention::open_rollback_journal_pair().await;
            db.conn()
                .busy_timeout(std::time::Duration::ZERO)
                .await
                .expect("no driver lock wait");
            let holder = rusqlite::Connection::open(dir.path().join("settings.db"))
                .expect("independent holder");
            holder
                .busy_timeout(std::time::Duration::ZERO)
                .expect("no holder lock wait");
            let mode: String = holder
                .pragma_query_value(None, "journal_mode", |row| row.get(0))
                .expect("journal mode");
            assert_eq!(mode, "delete", "the probe requires rollback journaling");
            holder
                .execute_batch("CREATE TABLE token_retry_control (value INTEGER NOT NULL)")
                .expect("prepare committed-write control");
            let before = db.change_token().await.expect("unlocked token");
            let counts_before = db.lock_retry_snapshot();
            let queries_before = db.connection_query_count();
            holder
                .execute_batch("BEGIN EXCLUSIVE; INSERT INTO token_retry_control VALUES (1)")
                .expect("hold an exclusive write until the token read is refused");

            let refusals = Arc::new(AtomicU32::new(0));
            let observed = Arc::clone(&refusals);
            let after = db
                .change_token_observed(move |attempt| {
                    assert_eq!(attempt, 1, "release follows the first actual lock refusal");
                    observed.fetch_add(1, Ordering::Relaxed);
                    holder.execute_batch("COMMIT").expect("release and commit");
                })
                .await
                .expect("the fresh sample succeeds after the rival commits");

            assert_eq!(refusals.load(Ordering::Relaxed), 1);
            assert_ne!(after, before, "the retried sample sees the external commit");
            assert_eq!(db.change_token().await.expect("stable token"), after);
            assert_eq!(db.lock_retry_snapshot(), counts_before);
            assert_eq!(db.connection_query_count(), queries_before);
            db.setting_set("token-local-control", &serde_json::json!(1))
                .await
                .expect("write through the sampled handle");
            assert_ne!(db.change_token().await.expect("local write token"), after);
        }
    }

    /// A fresh open migrates through every step to
    /// `user_version = SCHEMA_VERSION`, creating all base + trust + event-log +
    /// lsp + usage-skill tables, and re-opening the same file is idempotent.
    #[tokio::test]
    async fn fresh_open_creates_tables_at_current_version() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");

        let db = SettingsDb::open(&path).await.expect("first open");

        let v = pragma_user_version(&db).await;
        assert_eq!(v, SCHEMA_VERSION);
        // Literal, deliberately: the symbolic assertion above proves the
        // migrator REACHES the constant, this one proves the constant is the
        // value this build intends, so an unintended bump cannot pass silently.
        assert_eq!(v, 84);

        for table in [
            "settings",
            "harness_profiles",
            "prompt_templates",
            "workflow_defs",
            "trusted_paths",
            "workflow_events",
            "lsp_servers",
            "gdd_sessions",
            "usage_skills",
            "agent_routes",
            "summary_granularity",
            "prompt_groups",
            "prompt_profiles",
            "workflow_composites",
            "workflow_board_columns",
            "workflow_event_names",
            "workflow_gates",
            "workflow_run_replay",
            "unit_kind_rules",
            "shipped_seed_rows",
            "unit_language_rules",
            "enrichment_claims",
            "artifact_roots",
            "artifact_types",
            "prompt_group_types",
            "artifact_type_default_prompt",
            "trust_requests",
            "file_trust",
            "board_colours",
            "board_card_kinds",
            "board_entry_labels",
            "settings_decisions",
            "agent_types",
            "declared_runs",
            "agent_records",
            "agent_short_ids_given",
            "start_components",
            "start_profiles",
            "project_start_components",
            "project_start_profiles",
            "project_type_profiles",
        ] {
            let mut rows = db
                .conn()
                .query(
                    "SELECT name FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                )
                .await
                .expect("query sqlite_master");
            let row = rows
                .next()
                .unwrap_or_else(|| panic!("table {table} not created"));
            let name: String = row.get(0).expect("name");
            assert_eq!(name, table);
        }

        // Re-open the same file: migration is a no-op, still at current.
        let db2 = SettingsDb::open(&path).await.expect("reopen");
        assert_eq!(pragma_user_version(&db2).await, SCHEMA_VERSION);
    }

    /// A file stamped with a future `user_version` is refused, not read through
    /// stale column assumptions.
    #[tokio::test]
    async fn future_schema_version_is_rejected() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.conn()
            .execute_batch("PRAGMA user_version = 999")
            .await
            .expect("bump version");
        let err = crate::migrate::migrate(db.conn())
            .await
            .expect_err("must reject future version");
        let shown = err.to_string();
        let SettingsError::UnsupportedSchemaVersion { found, supported } = err else {
            panic!("expected UnsupportedSchemaVersion, got {err:?}");
        };
        assert_eq!(found, 999);
        assert_eq!(supported, SCHEMA_VERSION);
        // The fix first; the numbers stay as detail.
        assert!(
            shown.starts_with("This settings file is from a newer Hylla. Update Hylla to open it.")
                && shown.contains("999")
                && shown.contains(&SCHEMA_VERSION.to_string()),
            "{shown}"
        );
    }

    /// A real on-disk v1 file (base tables + `user_version = 1`, no
    /// `trusted_paths`) migrates UP to v2 on open: the trust table appears, the
    /// version advances, and a second open is a no-op. Locks the step migration
    /// + its idempotence.
    #[tokio::test]
    async fn v1_file_migrates_to_v2_idempotently() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");

        // Build a v1-shaped file directly (base tables + version stamp 1),
        // deliberately WITHOUT trusted_paths: the fixture IS an older release.
        {
            let conn = Connection::open(path.as_std_path()).await.expect("open");
            conn.execute_batch(
                "CREATE TABLE settings (key TEXT PRIMARY KEY NOT NULL, \
                 value TEXT NOT NULL, updated_at TEXT NOT NULL); \
                 PRAGMA user_version = 1;",
            )
            .await
            .expect("seed v1");
        }

        // Open migrates the v1 file up through every later step.
        let db = SettingsDb::open(&path).await.expect("open v1 file");
        assert_eq!(pragma_user_version(&db).await, SCHEMA_VERSION);

        // trusted_paths now exists and the trust API works.
        db.trust_set(
            "/seed/repo",
            crate::TrustKind::Repo,
            crate::TrustDecision::Trusted,
        )
        .await
        .expect("trust_set after migrate");
        assert_eq!(
            db.trust_check("/seed/repo/x").await.expect("check"),
            crate::TrustDecision::Trusted
        );

        // `lsp_servers` also materializes by step migration, not just
        // `trusted_paths`: set/get round-trips post-upgrade, which a step that
        // never created the table on an upgraded file could not satisfy.
        let server = LspServer {
            language: "rust".into(),
            command: "rust-analyzer".into(),
            args: vec!["--stdio".into()],
            root_markers: Some(vec!["Cargo.toml".into()]),
            install_hint: None,
        };
        db.lsp_set(&server).await.expect("lsp_set after migrate");
        assert_eq!(
            db.lsp_get("rust").await.expect("lsp_get after migrate"),
            server
        );

        // Re-open: idempotent no-op, still current, data preserved.
        let db2 = SettingsDb::open(&path).await.expect("reopen");
        assert_eq!(pragma_user_version(&db2).await, SCHEMA_VERSION);
        assert_eq!(
            db2.trust_check("/seed/repo/y").await.expect("check2"),
            crate::TrustDecision::Trusted
        );
    }

    /// A model setting has EXACTLY ONE storage key, derivable only from the
    /// shared builder — and the shared strip is its exact inverse. A row written
    /// under [`model_setting_key`] (the key EVERY surface mints) is recovered to
    /// the same `algo_id` by [`strip_model_setting_prefix`] (the key EVERY
    /// surface reads), against a REAL in-memory `settings.db`. Locks out a
    /// divergent namespace (`models.` vs `model_settings.`).
    #[tokio::test]
    async fn model_setting_key_and_strip_round_trip_through_real_db() {
        assert_eq!(model_setting_key("summaries"), "models.summaries");
        assert_eq!(
            strip_model_setting_prefix("models.summaries"),
            Some("summaries")
        );
        // A non-model row is skipped by the projection (no false positive).
        assert_eq!(strip_model_setting_prefix("harness.claude"), None);

        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set(
            &model_setting_key("summaries"),
            &serde_json::json!({"model": "openrouter/z-ai/glm-5.3-flash"}),
        )
        .await
        .expect("set");
        // The "other surface" read path (prefix-strip projection) recovers the
        // exact algo_id the writer minted — one row, one truth.
        let listing = db.setting_list(None).await.expect("list");
        let recovered: Vec<&str> = listing
            .items
            .iter()
            .filter_map(|e| strip_model_setting_prefix(&e.key))
            .collect();
        assert_eq!(recovered, ["summaries"]);
    }

    /// The declared lock wait reaches the connection the handle keeps, so every
    /// statement after the open waits on a rival process instead of refusing.
    /// Read back from SQLite itself: a race-based probe catches a missing wait
    /// only when the race happens to land.
    #[tokio::test]
    async fn the_declared_busy_timeout_is_set_on_the_opened_connection() {
        use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};

        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        cascade
            .push(Layer::defaults("[storage.write]\nbusy_timeout_ms = 4321\n").expect("override"));
        let declared =
            hylla_config::resolve_storage_write_contention(&cascade).expect("contention");
        let budget = OpenLockBudget::from_declared(&declared).expect("budget");
        assert_eq!(
            budget.busy_timeout(),
            std::time::Duration::from_millis(4321)
        );

        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = SettingsDb::open_with_lock_budget(&path, budget)
            .await
            .expect("open");
        let mut rows = db
            .conn()
            .query("PRAGMA busy_timeout", ())
            .await
            .expect("pragma");
        let ms: i64 = rows.next().expect("some").get(0).expect("i64");
        assert_eq!(ms, 4321);
    }

    async fn pragma_on(db: &SettingsDb, pragma: &'static str, reader: bool) -> i64 {
        let read = move |conn: &rusqlite::Connection| {
            conn.pragma_query_value(None, pragma, |row| row.get(0))
                .map_err(|e| SettingsError::CorruptRow(e.to_string()))
        };
        if reader {
            db.conn()
                .with_read(read)
                .await
                .expect("pragma on the reader")
        } else {
            db.conn()
                .with_conn(read)
                .await
                .expect("pragma on the writer")
        }
    }

    fn budget_waiting(wait: std::time::Duration) -> OpenLockBudget {
        OpenLockBudget::new(
            std::num::NonZeroU32::new(3).expect("nonzero"),
            std::time::Duration::from_millis(1),
            std::time::Duration::from_millis(5),
        )
        .with_busy_timeout(wait)
    }

    /// The reader is query-only and SQLite itself refuses a write there, so
    /// no read routed to it can store anything. The write connection is not,
    /// and an unsplit handle reads on the writer.
    #[tokio::test]
    async fn the_reader_is_query_only_and_waits_as_the_writer_does() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = SettingsDb::open_with_lock_budget(
            &path,
            budget_waiting(std::time::Duration::from_millis(1234)),
        )
        .await
        .expect("open");
        assert!(db.conn().has_reader(), "a WAL file handle keeps a reader");
        assert_eq!(pragma_on(&db, "query_only", true).await, 1);
        assert_eq!(pragma_on(&db, "query_only", false).await, 0);
        assert_eq!(pragma_on(&db, "busy_timeout", true).await, 1234);
        assert_eq!(pragma_on(&db, "busy_timeout", false).await, 1234);

        let refused: Result<usize, rusqlite::Error> = db
            .conn()
            .with_read(|conn| {
                Ok::<_, SettingsError>(conn.execute(
                    "INSERT INTO settings (key, value, updated_at) VALUES ('x', '1', 'now')",
                    (),
                ))
            })
            .await
            .expect("the turn ran");
        match refused {
            Err(rusqlite::Error::SqliteFailure(code, _)) => {
                assert_eq!(code.extended_code & 0xff, 8, "SQLITE_READONLY: {code:?}");
            }
            other => panic!("a write on the reader must be refused, got {other:?}"),
        }
        assert_eq!(
            db.setting_get("x").await.expect("read"),
            None,
            "nothing stored"
        );

        let plain = SettingsDb::open(&path).await.expect("open");
        assert!(plain.conn().has_reader());
        let memory = SettingsDb::open_in_memory().await.expect("memory");
        assert!(!memory.conn().has_reader());
        assert_eq!(pragma_on(&memory, "query_only", true).await, 0);
    }

    /// On a split handle the token samples the reader, a connection of its
    /// own, so this handle's commits move it as another process's do.
    #[tokio::test]
    async fn a_split_handles_token_moves_on_its_own_writes_and_on_others() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db =
            SettingsDb::open_with_lock_budget(&path, budget_waiting(std::time::Duration::ZERO))
                .await
                .expect("open");
        assert!(db.conn().has_reader());
        db.setting_set("k", &serde_json::json!(1))
            .await
            .expect("seed");
        let idle = db.change_token().await.expect("token");
        assert_eq!(db.change_token().await.expect("token"), idle, "stable");
        assert_eq!(db.clone().change_token().await.expect("token"), idle);

        db.setting_set("k", &serde_json::json!(2))
            .await
            .expect("write");
        let changed = db.change_token().await.expect("token");
        assert_ne!(changed, idle, "an own write moves the token");
        db.setting_set("k", &serde_json::json!(1))
            .await
            .expect("write back");
        let restored = db.change_token().await.expect("token");
        assert_ne!(restored, changed, "writing the old value back moves it");
        assert_ne!(restored, idle, "and never returns it to an earlier token");

        let other = rusqlite::Connection::open(path.as_std_path()).expect("other");
        other
            .execute("UPDATE settings SET value = '3' WHERE key = 'k'", ())
            .expect("external commit");
        let external = db.change_token().await.expect("token");
        assert_ne!(external, restored, "an external commit moves it");
        assert_eq!(db.change_token().await.expect("token"), external);
    }

    /// Reads `PRAGMA user_version` as an `i64` (test helper).
    async fn pragma_user_version(db: &SettingsDb) -> i64 {
        let mut rows = db
            .conn()
            .query("PRAGMA user_version", ())
            .await
            .expect("pragma");
        rows.next().expect("some").get(0).expect("i64")
    }
}
