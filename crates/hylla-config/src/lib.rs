//! Layered, fail-loud configuration for Hylla — the ONLY crate that reads
//! `std::env`.
//!
//! Every other crate that needs a configuration value goes through a
//! [`Cascade`] built here, never `std::env::var` directly. Centralizing the
//! read means:
//!
//! - Precedence is uniform everywhere: shipped definitions < `settings.db`
//!   rows < the process environment (most-specific-wins), and every resolved
//!   value keeps [`Provenance`] recording which layer set it. No host reads a
//!   settings file.
//! - A required key that is missing from every layer is a typed
//!   [`ConfigError::MissingKey`], never a silently-assumed default — Hylla
//!   fails loud rather than running with a guessed value.
//! - Per-model analogy thresholds ([`ThresholdTable`]) are read from one
//!   place, so nobody accidentally hardcodes a universal constant
//!   (per-model thresholds are a hard product invariant: different
//!   embedding/judge models have different score distributions).

pub mod board_embedding;
pub mod board_search;
pub use board_embedding::resolve_board_embedding_identity;
pub use board_search::{
    BOARD_SEARCH_KEY, BoardSearchChange, BoardSearchError, BoardSearchSettings,
};
pub mod account;
pub mod audit_retention;
pub mod batch_budget;
pub mod board_channel;
pub mod cascade;
pub mod components;
pub mod data_dir;
pub mod explorer;
pub mod file_modes_test_env;
pub mod git_identity;
pub mod ingest;
pub mod ingest_wait;
pub mod language_server_mark;
pub mod layered;
pub mod layers;
pub mod log_directive;
pub mod login_shell;
pub mod models;
pub mod nextest_env;
pub mod notify;
pub mod pdf_gate;
pub mod pdfium_test_env;
pub mod prompts;
pub mod provenance;
pub mod providers;
pub mod retired;
pub mod root_admission;
pub mod rows;
pub mod sessions_env;
pub mod shipped;
pub mod skip_list;
pub mod source_root;
pub mod split_size;
pub mod storage_write;
pub mod terminal_identity;
pub mod test_programs_env;
pub mod thresholds;
pub mod vector_search;
pub mod weights;
pub mod work_limits;
pub mod workflow_run;

pub use account::{
    Account, AccountError, AccountField, HYLLA_COMMAND, HYLLA_LINK_DIR, HyllaLinkError,
    account_from_passwd, hylla_link, installed_hylla,
};
pub use audit_retention::{
    AUDIT_RETENTION_DAYS_KEY, AUDIT_RETENTION_DEFAULTS_TOML, AUDIT_ROW, AuditRetentionDays,
    AuditRetentionValue, AuditRetentionWord, resolve_audit_retention_days,
};
pub use batch_budget::{
    EMBED_BATCH_DEFAULTS_TOML, resolve_max_batch_tokens, validate_batch_definition,
};
pub use board_channel::{
    BOARD_CHANNEL_POLL_INTERVAL_MS_KEY, BOARD_CHANNEL_ROW, BOARD_PERSON, BOARD_SYSTEM,
    RETIRED_BOARD_CHANNEL_KEYS, RecipientRefusal, board_name_refusal, is_board_name,
    is_board_name_char, recipient_refusal, refuse_retired_board_channel_keys,
    resolve_board_channel_interval, validate_board_channel_author,
};
pub use cascade::Cascade;
pub use components::{
    AUDIT_RETENTION_SHIPPED_JSON, AuditRow, BoardChannelRow, COMPONENTS, Component, ComponentOwner,
    DOC_ROW, DocRow, EMBED_BATCH_ROW, EXPLORER_ROW, EXPLORER_SHIPPED_JSON, EmbedBatchRow,
    ExplorerRow, GDD_ROW, GddRow, INGEST_WAIT_SHIPPED_JSON, IngestWaitRow, NOTIFY_ROW,
    NOTIFY_SHIPPED_JSON, NotifyRow, PDF_GATE_ROW, PDF_GATE_SHIPPED_JSON, PdfGateRow, ResolvedField,
    SPLIT_ROW, STORAGE_ADMISSION_ROW, STORAGE_ADMISSION_SHIPPED_JSON, STORAGE_ROW,
    STORAGE_WRITE_ROW, SplitRow, StorageAdmissionRow, StorageRow, StorageWriteRow,
    VECTOR_SEARCH_ROW, VectorSearchRow, WEIGHTS_ROW, WORK_LIMITS_ROW, WORKFLOW_RUN_ROW, WeightsRow,
    WorkLimitsRow, WorkflowRunRow, component, component_layer, merge_row, resolve_components,
    resolve_keys,
};
pub use data_dir::{
    DATA_DIR_VAR, DataDirs, DataFlavor, GDD_WAL_DIR_KEY, GivenRootError, HYLLA_APP_ID,
    PDFIUM_LIB_PATH_KEY, PathProvenance, RealDataDirRule, ResolvedPath, TERMINAL_SESSIONS_SOCKET,
    TEST_NO_REAL_DATA_DIR_VAR, account_database_home, resolve_data_dirs, resolve_gdd_wal_root,
    resolve_pdfium_lib_path, user_ssh_dir,
};
pub use git_identity::{COMMIT_EMAIL_KEY, COMMIT_NAME_KEY, GitIdentity, resolve_git_identity};
pub use ingest::{INGEST_DEFAULTS_TOML, resolve_file_root_kinds};
pub use ingest_wait::{
    INGEST_WAIT_DEFAULTS_TOML, INGEST_WAIT_MAX_MS, INGEST_WAIT_ROW, INGEST_WAIT_TIMEOUT_MS_KEY,
    resolve_ingest_wait,
};
pub use language_server_mark::LANGUAGE_SERVER_MARK_VAR;
pub use layered::resolve_layered;
pub use layers::{ENV_PREFIX, Layer, PinnedLeaf, hylla_env_names};
pub use log_directive::{RUST_LOG, resolve_log_directive};
pub use login_shell::EnvThenLoginShell;
pub use models::{
    AlgoModelSetting, FallbackPolicy, ModelEntry, ReasoningEffort, resolve_algo_model,
};
pub use notify::{
    ApnsSink, NOTIFY_APNS_KEY_ID_ENV_VAR_KEY, NOTIFY_APNS_KEY_PATH_ENV_VAR_KEY,
    NOTIFY_APNS_TEAM_ID_ENV_VAR_KEY, NOTIFY_APNS_TOPIC_KEY, NOTIFY_CONNECT_TIMEOUT_MS_KEY,
    NOTIFY_DEFAULTS_TOML, NOTIFY_ENABLED_KEY, NOTIFY_KIND_KEY, NOTIFY_TIMEOUT_MS_KEY,
    NOTIFY_TOKEN_ENV_VAR_KEY, NOTIFY_URL_KEY, NTFY_DEPRECATED_WARNING, NotifyConfig, NotifyKind,
    NotifySink, NtfySink, is_bundle_id, resolve_notify_config,
};
pub use pdf_gate::{PDF_GATE_DEFAULTS_TOML, PdfGateCaps, resolve_pdf_gate_caps};
pub use prompts::{
    DeclaredTaxonomy, NodeType, PROMPT_TAXONOMY_DEFAULTS_TOML, RequiredPrompt,
    node_type_from_union, resolve_all_node_types, resolve_declared_node_types, resolve_node_type,
    resolve_prompt_taxonomy,
};
pub use provenance::{Provenance, Resolved};
pub use providers::{
    EMBED_CONTENT_ALGO, EnvVarName, EnvVarNameRefusal, ProviderAuthMode, ProviderBaseUrl,
    ProviderConfig, ProviderModelRoute, ProviderRef, ProviderSetting, RESERVED_ENV_NAMES,
    RequestExtraCredential, ResolvedProviderModel, WireModel, resolve_provider,
    resolve_provider_model, resolve_secret_from_env, screen_request_extra, split_provider_model,
};
pub use retired::{
    IMPORTED_SUFFIX, PHONE_LINK_ROW, PhoneLinkMove, RETIRED_SETTINGS_FILE, RetiredDeclarations,
    RowMove, place_retired_declarations, remote_terminal_fields,
};
pub use root_admission::{RootAdmissionPolicy, resolve_root_admission};
pub use rows::{
    MODEL_ROW_PREFIX, PROVIDER_ROW_PREFIX, UnreadableDeclaration, cascade_over_rows,
    settings_row_layer, settings_row_layer_leaving_out_unreadable,
};
pub use shipped::{SHIPPED_DEFAULTS_TOML, push_shipped_defaults, shipped_defaults_document};
pub use skip_list::{
    PLAIN_TEXT_MAX_BYTES_SHIPPED, SKIP_DIRS_FIELD, SKIP_EXTENSIONS_FIELD, SKIP_FILENAMES_FIELD,
    SKIP_LIST_ROW, SKIP_LIST_SHIPPED_JSON, SKIP_PLAIN_TEXT_MAX_BYTES_FIELD, SkipListDeclaration,
    SkipListRow, resolve_skip_list,
};
// Keys stay module-scoped: `workflow_run`'s backoff keys already own the
// crate-root names.
pub use explorer::{
    EXPLORER_DEFAULTS_TOML, ExplorerProtection, PROTECTED_BUNDLES_KEY, PROTECTED_PATHS_KEY,
    resolve_explorer_protection,
};
pub use split_size::{SPLIT_DEFAULTS_TOML, SPLIT_MAX_CHARS_KEY, resolve_split_max_chars};
pub use storage_write::{
    STORAGE_WRITE_DEFAULTS_TOML, StorageWriteContention, resolve_storage_write_contention,
};
pub use terminal_identity::{
    TERMINAL_IDENTITY_VAR, TerminalIdentityError, terminal_identity, terminal_identity_refusal,
};
pub use thresholds::{
    CONCEPT_ANALOGY_POLICY_KEY, ConceptAnalogyPolicy, ModelThresholds, ThresholdTable,
};
pub use vector_search::{
    VECTOR_INDEX_KEYS, VECTOR_SEARCH_CANDIDATES_KEY, VECTOR_SEARCH_MODE_KEY, VectorSearchConfig,
    VectorSearchDeclaration, resolve_vector_search,
};
pub use weights::{WEIGHTS_DEFAULTS_TOML, WeightsConfig, resolve_weights_config};
pub use work_limits::{WORK_LIMITS_DEFAULTS_TOML, WorkLimitsDecl, resolve_work_limits};
pub use workflow_run::{
    BASE_BACKOFF_MS_KEY, EMITTER_CAPACITY_KEY, MAX_BACKOFF_MS_KEY, MAX_RETRIES_KEY,
    SPAWN_CONCURRENCY_KEY, STEP_CONCURRENCY_KEY, WORKFLOW_RUN_DEFAULTS_TOML, WorkflowRunBounds,
    resolve_workflow_run_bounds,
};

use std::path::PathBuf;

use camino::Utf8PathBuf;
use thiserror::Error;

/// Every way config resolution can fail.
///
/// All variants are typed and loud on purpose — callers branch on the
/// variant, never on a formatted message, and none of them represent a
/// silently-assumed default.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// A required dotted key was not present in any layer of the cascade.
    #[error("required config key `{0}` was not set in any layer (no silent default)")]
    MissingKey(String),

    /// A per-model threshold lookup found no entry for the given model id.
    #[error(
        "no thresholds are set for model `{0}`, and no other model's are used. Add them \
         in Settings > Models > Concept link thresholds, or with \
         `hylla settings set concepts.analogy_policy '<row>' --expected '<row as read>'`, \
         where the row as read is what `hylla settings get concepts.analogy_policy` \
         prints (null when none is set)"
    )]
    MissingModelThresholds(String),

    /// A shipped definition, or a TOML document a caller passed, was not valid
    /// TOML.
    #[error("failed to parse TOML in {path}")]
    ParseToml {
        path: Utf8PathBuf,
        #[source]
        source: toml::de::Error,
    },

    /// A table compiled into Hylla does not parse: a broken build, never a
    /// user's mistake.
    #[error("the shipped table {name} does not parse: {detail}")]
    ShippedTable { name: &'static str, detail: String },

    /// A resolved raw TOML value could not be deserialized into the type
    /// the caller requested. Names the layer that supplied it, so the operator
    /// is sent to the variable, file or row that holds the bad value.
    #[error("failed to deserialize config key `{key}` (from {provenance}) into the requested type")]
    Deserialize {
        key: String,
        /// The layer that supplied the malformed value.
        provenance: Provenance,
        /// The parser's reason. Boxed so every `Result` carrying this error
        /// stays small.
        #[source]
        source: Box<toml::de::Error>,
    },

    /// No explicit `data_dir` / fed base was given and the platform exposes
    /// no user data directory ([`dirs::data_dir`] returned `None`) — there
    /// is no safe location to guess, so this fails loud.
    #[error(
        "no platform data directory available; set HYLLA_DATA_DIR or feed a base dir \
         (no silent default)"
    )]
    NoPlatformDataDir,

    /// The platform data directory contained non-UTF-8 bytes; Hylla paths
    /// are UTF-8 (`camino`) end to end, so this is a loud error rather than
    /// a lossy conversion.
    #[error("platform data directory path is not valid UTF-8: {path:?}")]
    NonUtf8Path { path: PathBuf },

    /// A fed base directory had no final path component (e.g. a bare root),
    /// so no usable data-dir leaf could be derived.
    #[error("fed base directory `{0}` has no final path component")]
    EmptyFedBase(Utf8PathBuf),

    /// A test process reached a real data root: the platform default, or a
    /// named root, fed base or `storage.db_path` that is a real root or lies
    /// inside one. That is the developer's REAL state: opening it migrates and
    /// writes a live `settings.db`. `trigger` names the variable that marked
    /// the process as a test and `rule` the rule that fired, so the refusal
    /// says why as well as what. `path` is the path as it was given.
    #[error(
        "refused to resolve {rule} `{path}` in a test process ({trigger} is set); point \
         HYLLA_DATA_DIR, `data_dir` and any `storage.db_path` at a temp dir"
    )]
    RealDataDirRefused {
        path: Utf8PathBuf,
        trigger: &'static str,
        rule: data_dir::RealDataDirRule,
    },

    /// A path-valued cascade key resolved to an empty or whitespace-only
    /// string. Accepting it verbatim would resurrect cwd-relative writes
    /// (`data_dir`) or open a private anonymous temp db (`storage.db_path`)
    /// under FALSE provenance — a silent zero-persistence footgun, so it
    /// fails loud instead of being used.
    #[error("config key `{key}` resolved to an empty/whitespace-only path (no silent default)")]
    EmptyPathValue { key: String },

    /// A numeric bound resolved outside the range its own resolver declares.
    ///
    /// The message names the key and the offending value and stops there
    /// because the RANGE is the resolver's, not this variant's: a PDF-gate cap
    /// and a batch budget are always-on ceilings where zero is nonsense, while
    /// a retry count of zero is a real no-retry policy. Asserting one of those
    /// rules here would print a false reason beside the other.
    ///
    /// Never coerced to a working number and never read as "unlimited" (no
    /// silent caps) — a nonsense declaration is refused, not repaired.
    #[error(
        "config bound `{key}` was declared out of range with value {value} (refused, never coerced)"
    )]
    InvalidCap { key: String, value: i64 },

    /// A wait the app's webview cannot hold: browsers fire a timer above
    /// `ceiling` ms at once, so the app would stop waiting immediately.
    #[error(
        "`{key}` = {value} is above {ceiling} ms: browsers fire a longer timer at once, \
         so the app would stop waiting immediately"
    )]
    AboveTimerCeiling {
        key: String,
        value: i64,
        ceiling: i64,
    },

    /// A declared inventory list resolved to an EMPTY array. An empty
    /// inventory matches nothing, so every consumer reads it as "no entries
    /// apply" — indistinguishable from an absent limit (no silent caps).
    /// Disabling an inventory must be an explicit code change, never a
    /// stray empty list in a config file.
    #[error(
        "config key `{key}` resolved to an empty list; an empty inventory silently \
         matches nothing (no `[] = disabled`)"
    )]
    EmptyInventory { key: String },

    /// A literal list holds a blank entry, which as a path-name literal would
    /// match nothing a user meant and hides the typo that produced it.
    #[error("config key `{key}` holds a blank entry; remove it or name what it matches")]
    BlankListEntry { key: String },

    /// A literal list holds an entry the matcher can never equal, so the typo
    /// would skip nothing and say nothing.
    #[error("config key `{key}` holds {entry:?}, which can never match: {reason}")]
    UnmatchableListEntry {
        key: String,
        entry: String,
        reason: &'static str,
    },

    /// The `settings.db` skip-list row carries an unknown field, a wrongly
    /// typed value, or is not an object. `detail` is serde's own message.
    #[error("settings row `{key}` is not a valid skip list: {detail}")]
    InvalidSkipListRow { key: String, detail: String },

    /// A weighted-graph tuning parameter (blend weight, UCB coefficient, or
    /// activation decay half-life/floor) resolved to a value outside its
    /// valid domain — e.g. a negative half-life, a floor outside
    /// `[0.0, 1.0]`, a NaN/±∞. These keys are GLOBAL, so this is
    /// a corpus-wide misconfiguration, never a per-model one. Fail-loud:
    /// never silently clamped or default-coerced. `domain` is the
    /// single-sourced valid-range string from the offending key's check.
    #[error(
        "weights config key `{key}` = {value} is outside its valid domain ({domain}); \
         no silent clamp"
    )]
    WeightOutOfDomain {
        key: String,
        value: f64,
        domain: &'static str,
    },

    /// `search.vector.mode` named neither `exact` nor `approximate`. Refused
    /// rather than read as exact: the operator asked for something, and
    /// guessing which would hide the typo.
    #[error("vector search mode `{value}` is not one of exact|approximate (no silent default)")]
    UnsupportedVectorSearchMode { value: String },

    /// An approximate-mode parameter was declared while approximate is not.
    /// Nothing would read it, so the operator's belief that it is set would
    /// be silently false.
    #[error(
        "config key `{key}` tunes the approximate vector index, but `search.vector.mode` \
         does not declare `approximate`; nothing would read it"
    )]
    VectorSearchParameterWithoutApproximate { key: String },

    /// An approximate index parameter the index engine would refuse or
    /// misread: a non-positive `alpha`, which the engine takes as "unset", or
    /// an unknown neighbour compression.
    #[error("vector index parameter `{key}` = {value} refused: {reason}")]
    InvalidVectorIndexParameter {
        key: String,
        value: String,
        reason: String,
    },

    /// A `settings.db` component row carries an unknown field, a wrongly typed
    /// value, or is not an object. `detail` is serde's own message, which names
    /// the field.
    #[error("settings row `{key}` is not a valid declaration: {detail}")]
    InvalidSettingsRow { key: String, detail: String },

    /// A board-channel author that is blank or padded names no one who can ask.
    #[error("board channel author {value:?} must be non-blank and unpadded")]
    InvalidBoardChannelAuthor { value: String },

    /// A board-channel key serve no longer reads. Refused, never ignored: an
    /// ignored `enabled = true` is a channel the operator believes is on.
    #[error(
        "`{key}` is declared ({provenance}) but no longer read: turn the board channel on with \
         `hylla serve --board-channel <author>` and remove this declaration"
    )]
    RetiredBoardChannelKey { key: String, provenance: String },

    /// The git commit identity was PARTIALLY configured — exactly one of
    /// `gdd.commit_name` / `gdd.commit_email` was set. The GDD-commit signature
    /// needs BOTH halves; a lone half would leave `commit_as` to guess the
    /// other, which is exactly the ambient-gitconfig read the isolation model
    /// forbids. Fail loud: set both or neither.
    #[error(
        "git commit identity is partially configured: `{present}` is set but `{missing}` is not \
         (both name and email are required together; no silent default)"
    )]
    PartialGitIdentity { present: String, missing: String },

    /// A git commit identity key was present but resolved to an empty/
    /// whitespace-only value. An empty name/email produces a garbage commit, so
    /// this is a loud typed error naming the offending key rather than a silent
    /// blank signature — unset BOTH keys to serve without a commit identity.
    #[error(
        "git commit identity key `{key}` resolved to an empty/whitespace-only value \
         (no silent default; unset both identity keys to serve without one)"
    )]
    EmptyIdentityValue { key: String },

    /// A `models.<algo_id>` entry is a BARE SCALAR, the old shape. The
    /// value is now a TABLE (`.model`/`.reasoning_effort`/…). A bare
    /// scalar is REJECTED rather than silently reinterpreted as `.model` so a
    /// stale config surfaces as a loud migrate-to-table error (no silent
    /// coercion), naming the exact algorithm and keypath to fix.
    #[error(
        "config key `{keypath}` for algorithm `{algo_id}` is a bare scalar; the \
         `models.<algo_id>` value is now a table (set `{keypath}.model` etc.); no silent coercion"
    )]
    BareScalarModel { algo_id: String, keypath: String },

    /// A `models.<algo_id>.model` key was present but resolved to an empty/
    /// whitespace-only identifier. There is NO bundled algorithm-model default,
    /// so a blank model is a loud typed error naming the algorithm, never
    /// a silently-guessed model.
    #[error(
        "model identifier `{keypath}` for algorithm `{algo_id}` resolved to an \
         empty/whitespace-only value (no bundled default; no silent coercion)"
    )]
    EmptyModelId { algo_id: String, keypath: String },

    /// A `models.<algo_id>.reasoning_effort` value is outside the normalized
    /// domain. Fail loud with the offending value rather than coercing to a
    /// default tier. Provider-CAPABILITY mismatch is a separate adapter-time
    /// check.
    #[error(
        "reasoning effort `{value}` for algorithm `{algo_id}` is not one of {} (no silent default)",
        crate::ReasoningEffort::domain()
    )]
    UnsupportedEffort { algo_id: String, value: String },

    /// A `models.<algo_id>.max_input_tokens` cap resolved to a non-positive
    /// integer. Embedding caps are ALWAYS ON: there is no
    /// `0 = unlimited`, so a zero/negative value is a loud typed error naming
    /// the algorithm and value.
    #[error(
        "embedding cap `models.{algo_id}.max_input_tokens` must be a positive integer \
         (caps are always on; got {value}, there is no `0 = unlimited`)"
    )]
    InvalidModelCap { algo_id: String, value: i64 },

    /// A `models.<algo_id>.embedding_dim` resolved OUTSIDE `1..=u32::MAX`.
    /// The vector index width is a hard, fixed dimensionality wired straight into
    /// the storage adapter as a [`NonZeroU32`](core::num::NonZeroU32)
    /// (`configure_embedding_dim`, the vector column's width), so a value ≤ 0 OR > `u32::MAX`
    /// is UNREPRESENTABLE downstream — accepting it would validate + persist +
    /// resolve a width that then panics/fails at `configure_embedding_dim` (S5).
    /// Rejected LOUD at the config boundary (both `validate` and
    /// `resolve_algo_model`), naming the algorithm, value, and the exact bound,
    /// rather than a silently-coerced/truncated default (no silent caps: the
    /// dim is a fixed parameter, never guessed or wrapped).
    #[error(
        "embedding dimension `models.{algo_id}.embedding_dim` must be in `1..=4294967295` \
         (u32 vector-index width; got {value}, no `0 = unset` and no value above u32::MAX)"
    )]
    InvalidEmbeddingDim { algo_id: String, value: i64 },

    /// An algorithm that MUST embed has no `models.<algo_id>.embedding_dim`
    /// configured. The field is syntactically optional at the cascade layer (a
    /// non-embedding algo has no vector width), so absence resolves to `None`;
    /// but wiring the storage vector index needs a
    /// concrete dimension, and a `None` silently read as some default width is
    /// exactly the guessed-parameter footgun the dim-as-parameter ruling
    /// forbids. Fail loud HERE via
    /// [`ModelEntry::require_embedding_dim`] rather than punting a
    /// wrong-width-index footgun downstream.
    #[error(
        "embedding algorithm `{algo_id}` has no `models.{algo_id}.embedding_dim` configured; \
         the vector index width is a required fixed parameter (no silent default width)"
    )]
    MissingEmbeddingDim { algo_id: String },

    /// `models.<algo_id>.request_dimensions = true` with no `embedding_dim`:
    /// there is no width to ask the model for.
    #[error(
        "`models.{algo_id}.request_dimensions` is true but `models.{algo_id}.embedding_dim` \
         is not set; declare the width to request"
    )]
    RequestDimensionsWithoutWidth { algo_id: String },

    /// A `models.<algo_id>.margin` safety buffer resolved to a NEGATIVE integer.
    /// The margin is subtracted from `max_input_tokens` to form the effective
    /// pre-flight cap (effective cap = cap − margin); it is optional (absent =
    /// 0, no buffer) but a present value must be ≥ 0. A value ≥ the cap is NOT
    /// rejected here — that is a live-config choice the guard reports loud at
    /// embed time (every input `TooLong`), not a parse-time defect.
    #[error(
        "embedding margin `models.{algo_id}.margin` must be a non-negative integer \
         (got {value}; absent = no buffer)"
    )]
    InvalidModelMargin { algo_id: String, value: i64 },

    /// A `models.<algo_id>.fallback_policy` value is outside the domain
    /// `resummarize|split|reject`. Fail loud rather
    /// than coercing; phase-VALIDITY (`resummarize` invalid for content) is the
    /// consuming phase's separate check.
    #[error(
        "fallback policy `{value}` for algorithm `{algo_id}` is not one of \
         resummarize|split|reject (no silent default)"
    )]
    UnsupportedFallbackPolicy { algo_id: String, value: String },

    /// An algorithm that MUST embed (its output is fed to the embedder) has no
    /// `models.<algo_id>.max_input_tokens` cap configured. The field is
    /// syntactically optional at the cascade layer (a non-embedding algo has no
    /// cap), so absence resolves to `None`; but the embedding pre-flight guard
    /// requires one, and a `None` treated as "no ceiling" is exactly a silent
    /// cap. Fail loud HERE via
    /// [`ModelEntry::require_max_input_tokens`] rather than punting an
    /// uncapped-embedding footgun downstream.
    #[error(
        "embedding algorithm `{algo_id}` has no `models.{algo_id}.max_input_tokens` cap \
         configured; embedding caps are mandatory (there is no uncapped-embedding mode)"
    )]
    MissingEmbeddingCap { algo_id: String },

    /// A `models.<algo_id>` write DTO ([`models::AlgoModelSetting`]) carried an
    /// algorithm id OUTSIDE the canonical keypath charset (lowercase ascii
    /// `[a-z0-9_]`, no `__`, non-empty). Such an id does NOT survive the
    /// env-layer projection round-trip: `to_layer_pairs` uppercases the id and
    /// the cascade reader lowercases + splits on `__`, so an UPPERCASE char or
    /// an embedded `__` flattens to a DIFFERENT keypath than
    /// [`models::resolve_algo_model`] reads — silently misrouting the setting
    /// (written to `models.foo__bar.*`, read from `models.foo.bar.*`; or
    /// written to `models.foo.*`, read from `models.Foo.*`). Rejected LOUD at
    /// the write boundary rather than persisted to a divergent key (no silent
    /// misroute). `reason` names the specific charset violation.
    #[error(
        "algorithm id `{algo_id}` is not a canonical key segment ({reason}); \
         expected non-empty lowercase [a-z0-9_] with no `__` (no silent misroute)"
    )]
    InvalidAlgoId {
        algo_id: String,
        reason: &'static str,
    },

    /// A provider name cannot safely address one `[providers.<provider>]`
    /// table or survive the env nesting projection as one canonical segment.
    #[error(
        "provider id is not a canonical key segment ({reason}); \
         expected non-empty lowercase [a-z0-9_] with no `__` or trailing `_`"
    )]
    InvalidProviderId { reason: &'static str },

    /// A model setting is not a valid `<provider>/<wire-model>` route.
    #[error("provider-prefixed model is invalid: {reason}")]
    InvalidProviderModel { reason: &'static str },

    /// A provider base URL is not an absolute HTTP(S) endpoint shape.
    ///
    /// The rejected URL is deliberately omitted: malformed input may contain
    /// userinfo credentials, which must not leak through error `Debug`/`Display`.
    #[error("provider `{provider}` base_url is invalid: {reason}")]
    InvalidProviderBaseUrl {
        provider: String,
        reason: &'static str,
    },

    /// `auth_mode` is outside the closed `none|api_key` domain.
    #[error(
        "provider `{provider}` auth_mode is not one of none|api_key \
         (no silent auth default)"
    )]
    UnsupportedProviderAuthMode { provider: String },

    /// A `providers.<p>.response_format` declaration is not a JSON object, so
    /// no request could carry it. Refused at the settings surface, while the
    /// operator is still looking at what they typed; the wire adapter refuses
    /// again when it builds its client, and THAT is the enforcing boundary.
    #[error("provider `{provider}` declares an unusable response_format: {reason}")]
    InvalidResponseFormat {
        /// Which provider table the declaration sits in.
        provider: String,
        /// What is wrong with it — never the declaration itself.
        reason: String,
    },

    /// A `providers.<p>.request_extra` declaration is not a JSON object, so it
    /// cannot be merged into a request body. Refused where the operator writes
    /// it; the wire adapter refuses again, and alone refuses a key colliding
    /// with a field Hylla sets, because only the adapter owns those fields.
    #[error("provider `{provider}` declares an unusable request_extra: {reason}")]
    InvalidRequestExtra {
        /// Which provider table the declaration sits in.
        provider: String,
        /// What is wrong with it — never the declaration itself.
        reason: String,
    },

    /// A `providers.<p>.request_extra` declaration carries a credential. Hylla
    /// stores no key, so it is refused where it is written and where it is
    /// resolved. The reason holds no value from the declaration.
    #[error(
        "provider `{provider}` request_extra {reason}; Hylla stores no key, so \
         name the key's environment variable in key_env_var instead"
    )]
    CredentialInRequestExtra {
        /// Which provider table the declaration sits in.
        provider: String,
        /// Which rule fired, never the declared value.
        reason: providers::RequestExtraCredential,
    },

    /// A `providers.<p>.response_format` declaration carries a credential. It is
    /// sent to the provider as `request_extra` is, so it is refused the same
    /// way. The reason holds no value from the declaration.
    #[error(
        "provider `{provider}` response_format {reason}; Hylla stores no key, so \
         name the key's environment variable in key_env_var instead"
    )]
    CredentialInResponseFormat {
        /// Which provider table the declaration sits in.
        provider: String,
        /// Which rule fired, never the declared value.
        reason: providers::RequestExtraCredential,
    },

    /// Authless providers must not name an unused secret source.
    #[error(
        "provider `{provider}` uses auth_mode `none` but sets key_env_var; \
         remove the key name rather than silently ignoring it"
    )]
    ProviderKeyEnvForbidden { provider: String },

    /// API-key providers require a secret-source name for the later adapter
    /// boundary; the value itself is deliberately not resolved here.
    #[error(
        "provider `{provider}` uses auth_mode `api_key` but has no key_env_var \
         (the environment-variable name is required)"
    )]
    ProviderKeyEnvRequired { provider: String },

    /// API-key environment-variable names use a canonical uppercase domain so
    /// later adapter construction cannot ambiguously reinterpret them.
    ///
    /// The rejected value is deliberately omitted: an operator may have pasted
    /// the secret value instead of its environment-variable name, and neither
    /// typed-error storage nor `Debug`/`Display` may retain it. `reason` is a
    /// closed value-free discriminant for that same reason.
    #[error("provider `{provider}` key_env_var {reason}")]
    InvalidProviderKeyEnvVar {
        provider: String,
        /// The single rule that fired, so the refusal is diagnosable without
        /// reciting every rule at an operator who broke one.
        reason: providers::EnvVarNameRefusal,
    },

    /// A declared required prompt entry named no expected registry key. An
    /// entry that resolves to something UNSTATED is indistinguishable from one
    /// mapped wrongly, so a coverage gate reading it back could only prove the
    /// pair reaches SOME registered template — never the right one. Loud here,
    /// naming the pair, rather than silently resolved.
    #[error(
        "required prompt entry for semantic kind `{kind}` action `{action}` declares no \
         expected registry key (an unstated expectation is ungradable)"
    )]
    MissingExpectedPromptKey { kind: String, action: String },

    /// One raw node kind was declared twice under `{key}`. The later entry would
    /// silently shadow the earlier, and neither is more specific than the other
    /// — an operator cannot see which one is live, so it fails loud instead.
    #[error("config key `{key}` declares raw node kind `{raw}` more than once (no silent shadow)")]
    DuplicateNodeType { key: String, raw: String },

    /// A DECLARED secret variable resolved to nothing usable at call time.
    ///
    /// Only the NAME is stored: the variable may hold a live credential, and a
    /// blank/absent read is equally undiagnosable from its value. Unset and
    /// not-unicode collapse here deliberately — both mean "export it".
    #[error(
        "environment variable `{var}` is unset or blank; export the secret it names \
         (its value is never logged, stored, or placed in an error)"
    )]
    SecretEnvVarUnset { var: String },

    /// A DECLARED non-secret environment variable held bytes that are not
    /// UTF-8.
    ///
    /// Only the NAME is rendered. The bytes are unprintable by definition and
    /// an operator who mistyped one variable may have pasted another, so a
    /// lossy echo would risk leaking a value that has no business in an error.
    /// Loud rather than read as unset: a PRESENT declaration that reads as
    /// absent hands the caller a silent default the operator never asked for.
    #[error(
        "environment variable `{var}` is set to bytes that are not valid UTF-8; \
         fix the declaration (its value is never rendered here)"
    )]
    NonUtf8EnvVar { var: String },

    /// A DECLARED variable has no value in any place looked: this process's
    /// environment, then a new terminal's. `looked_in` names those places; the
    /// value is never rendered.
    #[error(
        "`{var}` is unset or blank in {looked_in}; export it in your shell's startup file \
         (its value is never logged, stored, or placed in an error)"
    )]
    DeclaredVarAbsent {
        var: String,
        looked_in: &'static str,
    },

    /// `notify.url` has the wrong shape. The URL is never rendered: an ntfy
    /// topic name is itself a credential on a public server.
    #[error("notify.url is invalid: {reason}")]
    InvalidNotifyUrl { reason: &'static str },

    /// `notify.kind` names a sink Hylla cannot speak.
    #[error("notify.kind `{value}` is not a supported sink (supported: apns; ntfy, deprecated)")]
    UnsupportedNotifyKind { value: String },

    /// `notify.kind` lists one sink twice.
    #[error("notify.kind lists `{value}` twice; name each sink once")]
    DuplicateNotifyKind { value: String },

    /// `notify.apns_topic` is not a bundle id. The value is not rendered: a
    /// wrong paste may be something other than a topic.
    #[error("notify.apns_topic is not a bundle id such as `io.hylla.mobile`")]
    InvalidApnsTopic,

    /// A `notify.*_env_var` field declares something that is not a variable
    /// name. The value is never rendered: it may be a pasted secret.
    #[error("`{key}` {reason}")]
    InvalidNotifyEnvVar {
        /// The field, e.g. `notify.apns_key_id_env_var`.
        key: String,
        /// The single rule that fired.
        reason: providers::EnvVarNameRefusal,
    },
}

/// The ONE lock every env-touching test in this crate takes — readers as well
/// as writers, since a read concurrent with `set_var` is the race.
///
/// `std::env::set_var`/`remove_var` mutate process-global state shared by
/// every test in this lib binary, and a module-local mutex cannot exclude a
/// sibling module's test that locks a DIFFERENT static — so the lock has to
/// live above all of them for the exclusion to be real.
#[cfg(test)]
pub(crate) static ENV_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes [`ENV_MUTEX`], ignoring poisoning: every mutation goes through
/// [`RestoreVar`], so a panicking env test still leaves the environment as it
/// found it and a poisoned lock carries no corruption worth failing every
/// later test over.
#[cfg(test)]
pub(crate) fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    ENV_MUTEX.lock().unwrap_or_else(|e| e.into_inner())
}

/// The ONLY place this crate mutates the process environment: one variable's
/// prior declaration, put back on drop so a panicking test cannot leak a
/// value into whichever test runs next.
///
/// `OsString`, not `String`: an ambient non-UTF-8 value must survive a test
/// that reads one deliberately as an error.
///
/// Callers hold [`lock_env`] for the guard's whole lifetime — that is the
/// caller-supplied synchronization edition 2024 makes `set_var`/`remove_var`
/// `unsafe` to demand, and it is what the SAFETY comments below rest on.
#[cfg(test)]
pub(crate) struct RestoreVar {
    key: &'static str,
    prior: Option<std::ffi::OsString>,
}

#[cfg(test)]
impl RestoreVar {
    /// Records the current declaration without changing it.
    pub(crate) fn capture(key: &'static str) -> Self {
        Self {
            key,
            prior: std::env::var_os(key),
        }
    }

    /// Captures, then sets — the shape a test wants when it declares a value.
    pub(crate) fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let guard = Self::capture(key);
        guard.overwrite(value);
        guard
    }

    /// Captures, then unsets — for a test whose subject is absence.
    pub(crate) fn unset(key: &'static str) -> Self {
        let guard = Self::capture(key);
        guard.clear();
        guard
    }

    /// Re-declares while the guard lives, for a test walking several values of
    /// one variable; the capture from construction still governs restoration.
    pub(crate) fn overwrite(&self, value: impl AsRef<std::ffi::OsStr>) {
        // SAFETY: the caller holds `lock_env`, so this crate has no concurrent
        // env access; see the type docs.
        unsafe { std::env::set_var(self.key, value) };
    }

    /// Unsets while the guard lives; restoration is still from construction.
    pub(crate) fn clear(&self) {
        // SAFETY: as in `overwrite`.
        unsafe { std::env::remove_var(self.key) };
    }
}

#[cfg(test)]
impl Drop for RestoreVar {
    fn drop(&mut self) {
        // SAFETY: as in `RestoreVar::overwrite`.
        unsafe {
            match self.prior.take() {
                Some(prior) => std::env::set_var(self.key, prior),
                None => std::env::remove_var(self.key),
            }
        }
    }
}

#[cfg(test)]
mod error_render_tests {
    use super::*;

    /// A name refused for LENGTH used to be told its character class was wrong, so
    /// the ceiling must reach the operator — and it must come FROM the constant, or
    /// raising `MAX_LEN` silently starts quoting a number that no longer applies.
    #[test]
    fn length_refusal_names_the_derived_ceiling_and_never_the_rejected_name() {
        let name = "A".repeat(providers::EnvVarName::MAX_LEN + 32);
        let err = providers::EnvVarName::parse("claude_code", name.clone())
            .expect_err("a name past the ceiling is refused");

        for rendered in [
            format!("{err}"),
            format!("{err:#}"),
            format!("{err:?}"),
            format!("{err:#?}"),
        ] {
            assert!(
                rendered.contains("claude_code"),
                "the declaration must be named: {rendered}"
            );
            assert!(
                !rendered.contains(&name),
                "the rejected string may be the secret: {rendered}"
            );
        }

        let display = format!("{err}");
        assert!(
            display.contains(&providers::EnvVarName::MAX_LEN.to_string()),
            "the ceiling must be readable: {display}"
        );
        assert!(
            display.contains("bytes"),
            "the ceiling must read as a length, not a bare number: {display}"
        );
    }
}

/// Locks the two claims the `unsafe` env blocks rest on, over this crate's own
/// sources: nothing but [`RestoreVar`] mutates the environment, and no test
/// SPELLED one of [`ENV_CALLS`] touches it without [`lock_env`] appearing in
/// code between the enclosing `fn` header and the call.
///
/// A convention cannot be checked by the tests that follow it — a new test
/// reading `env::var` unlocked is exactly the case a passing suite would not
/// notice, which is why the oracle reads the bytes instead.
///
/// The claim is bounded by what a PER-LINE lexer can see, and the exclusions
/// are stated so nobody reads more into a green run. The lexer carries no
/// state across a line boundary, so any body left open at a line end — a
/// multi-line string or raw string, a block comment — is read as code on its
/// continuation lines, and a `lock_env()` there reads as a lock. Beyond that:
/// an env call reached through a binding or fn pointer rather than one of the
/// [`ENV_CALLS`] spellings; an aliased import (`use std::env::var as v`); a
/// call split across lines; a lock taken then released (`let _ = lock_env()`,
/// `drop(_guard)`) or taken in an inner scope; the fn-NAME exemption for the
/// guard's own methods in `lib.rs`; the non-recursive walk (a future `src/sub/`
/// is unscanned); and `tests/`, which is outside the walk entirely.
///
/// The lock these tests police binds only under a single-process run of the
/// lib tests: nextest runs one process per test, so a mutation there cannot
/// race a sibling and [`ENV_MUTEX`] excludes nothing. That shape is reachable
/// from the gate through `xtask/src/main.rs`'s nextest-less fallback, which
/// runs `cargo test --workspace` and so runs every lib test in one process —
/// on a machine with nextest installed, only that fallback or a hand-run of
/// `cargo test --lib` reaches the race this lock excludes.
#[cfg(test)]
mod env_lock_scan_tests {
    /// Every process-environment call shape the scan searches for — the
    /// guard's own constructors AND its mutators, since they read and write the
    /// environment just as directly and carry the same lock precondition, and
    /// this crate's own readers, which reach it with no `env::` text at the
    /// call site and would otherwise be invisible to the scan. Entries with no
    /// call site in the crate today are deliberate: a listed shape that nobody
    /// writes costs nothing, an unlisted one that someone writes is a hole.
    const ENV_CALLS: [&str; 26] = [
        "env::var(",
        "env::var_os(",
        "env::vars(",
        "env::vars_os(",
        "env::set_var(",
        "env::remove_var(",
        "RestoreVar::capture(",
        "RestoreVar::set(",
        "RestoreVar::unset(",
        ".overwrite(",
        ".clear(",
        "Layer::from_env(",
        "Self::from_env(",
        "Cascade::standard(",
        "cascade_over_rows(",
        "resolve_log_directive(",
        "resolve_secret_from_env(",
        "real_data_dir_trigger(",
        "llvm_profile_file(",
        "sessions_test_faults(",
        "sessions_test_fault(",
        "hylla_env_names(",
        "terminal_identity(",
        "pdfium_test_lib_dir(",
        "pdfium_test_required(",
        "nextest_test_group(",
    ];

    /// [`super::RestoreVar`] methods that touch the environment ON BEHALF of a
    /// caller already holding the lock. Nothing else may skip it. Every guard
    /// method [`ENV_CALLS`] spells belongs here because the guard calls itself:
    /// `RestoreVar::set` reaches `.overwrite(` and `RestoreVar::unset` reaches
    /// `.clear(`, both [`ENV_CALLS`] entries, so without the exemption those
    /// two bodies redden the scan with no unlocked site existing.
    const GUARD_FNS: [&str; 6] = ["capture", "set", "unset", "overwrite", "clear", "drop"];

    struct Site {
        file: String,
        line: usize,
        call: &'static str,
        enclosing: String,
        /// `lock_env()` appears between the enclosing `fn` header and the call.
        locked: bool,
        /// At or after the file's first `cfg` attribute naming `test`, i.e.
        /// test-only code.
        in_test_region: bool,
    }

    impl Site {
        fn mutates(&self) -> bool {
            self.call.contains("set_var") || self.call.contains("remove_var")
        }

        fn is_guard_internal(&self) -> bool {
            self.file == "lib.rs" && GUARD_FNS.contains(&self.enclosing.as_str())
        }

        /// A failure must be navigable to the offending line, not merely counted.
        fn describe(&self) -> String {
            format!(
                "{}:{} {} in fn {}",
                self.file, self.line, self.call, self.enclosing
            )
        }
    }

    fn describe_all(sites: &[&Site]) -> Vec<String> {
        sites.iter().map(|s| s.describe()).collect()
    }

    /// Which literal or comment, if any, is open at a character. The shape is
    /// ported from `xtask/src/env_guard.rs` (`code_lines`, `try_open_string`,
    /// `char_literal_end`) rather than imported: hylla-config is upstream of
    /// xtask and must not depend on it.
    #[derive(Clone, Copy)]
    enum Lex {
        Code,
        Str,
        RawStr(usize),
        Block(u32),
    }

    /// Keeps `for`/`error` from reading as an `r`/`b` string prefix.
    fn is_ident_char(c: char) -> bool {
        c.is_alphanumeric() || c == '_'
    }

    fn raw_close_matches(chars: &[char], at: usize, hashes: usize) -> bool {
        (0..hashes).all(|k| chars.get(at + k) == Some(&'#'))
    }

    /// A string opening at `i` — normal `"`, byte `b"`, raw `r#"…`, byte-raw
    /// `br#"…` — as its carry plus the delimiter's char width.
    fn try_open_string(chars: &[char], i: usize) -> Option<(Lex, usize)> {
        let mut k = i;
        if chars.get(k) == Some(&'b') {
            k += 1;
        }
        if chars.get(k) == Some(&'r') {
            let mut h = k + 1;
            let mut hashes = 0;
            while chars.get(h) == Some(&'#') {
                hashes += 1;
                h += 1;
            }
            return (chars.get(h) == Some(&'"')).then_some((Lex::RawStr(hashes), h + 1 - i));
        }
        (chars.get(k) == Some(&'"')).then_some((Lex::Str, k + 1 - i))
    }

    /// The index just past a char literal starting at `i`, or `None` for a
    /// lifetime tick. `'"'` and `'\''` are the shapes a bare quote count reads
    /// backwards, and both occur in this crate.
    fn char_literal_end(chars: &[char], i: usize) -> Option<usize> {
        if chars.get(i + 1) == Some(&'\\') {
            let mut k = i + 2;
            if chars.get(k) == Some(&'u') {
                while k < chars.len() && chars[k] != '}' {
                    k += 1;
                }
                if k < chars.len() {
                    k += 1;
                }
            } else {
                k += 1;
            }
            return (chars.get(k) == Some(&'\'')).then_some(k + 1);
        }
        (chars.get(i + 2) == Some(&'\'')).then_some(i + 3)
    }

    /// One line seen through the lexer: `blanked` is the line with every
    /// literal and block-comment body replaced by spaces, `comment_at` the byte
    /// offset of its first code-context `//`.
    ///
    /// Blanks, not deletions, so the surviving text cannot join across a
    /// removed literal and mint a marker nobody wrote. Comment TEXT survives in
    /// `blanked` on purpose: dropping comments is [`code_only`]'s decision and
    /// dropping literals is [`unquoted`]'s, so a revert of either one stays
    /// visible to a test instead of being masked by the other.
    struct LineCode {
        blanked: String,
        comment_at: Option<usize>,
    }

    fn lex_line(line: &str) -> LineCode {
        fn blank(out: &mut String, chars: &[char], from: usize, to: usize) {
            for c in &chars[from.min(chars.len())..to.min(chars.len())] {
                for _ in 0..c.len_utf8() {
                    out.push(' ');
                }
            }
        }

        let chars: Vec<char> = line.chars().collect();
        let mut blanked = String::with_capacity(line.len());
        let mut comment_at = None;
        let mut lex = Lex::Code;
        let mut byte = 0usize;
        let mut i = 0usize;

        while i < chars.len() {
            let c = chars[i];
            let width = |from: usize, to: usize| -> usize {
                chars[from.min(chars.len())..to.min(chars.len())]
                    .iter()
                    .map(|c| c.len_utf8())
                    .sum()
            };
            match lex {
                Lex::Block(nest) => {
                    let step = if c == '*' && chars.get(i + 1) == Some(&'/') {
                        lex = if nest <= 1 {
                            Lex::Code
                        } else {
                            Lex::Block(nest - 1)
                        };
                        2
                    } else if c == '/' && chars.get(i + 1) == Some(&'*') {
                        lex = Lex::Block(nest + 1);
                        2
                    } else {
                        1
                    };
                    blank(&mut blanked, &chars, i, i + step);
                    byte += width(i, i + step);
                    i += step;
                }
                Lex::Str => {
                    let step = if c == '\\' { 2 } else { 1 };
                    if c == '"' {
                        lex = Lex::Code;
                    }
                    blank(&mut blanked, &chars, i, i + step);
                    byte += width(i, i + step);
                    i += step;
                }
                Lex::RawStr(hashes) => {
                    let step = if c == '"' && raw_close_matches(&chars, i + 1, hashes) {
                        lex = Lex::Code;
                        1 + hashes
                    } else {
                        1
                    };
                    blank(&mut blanked, &chars, i, i + step);
                    byte += width(i, i + step);
                    i += step;
                }
                Lex::Code => {
                    if c == '/' && chars.get(i + 1) == Some(&'/') {
                        // The rest is prose; it is kept verbatim so `unquoted`
                        // can still see it, and lexing stops so an apostrophe
                        // or quote in prose cannot open a literal.
                        comment_at = Some(byte);
                        blanked.extend(&chars[i..]);
                        break;
                    }
                    if c == '/' && chars.get(i + 1) == Some(&'*') {
                        lex = Lex::Block(1);
                        blank(&mut blanked, &chars, i, i + 2);
                        byte += width(i, i + 2);
                        i += 2;
                        continue;
                    }
                    let prefix_ok = i == 0 || !is_ident_char(chars[i - 1]);
                    if prefix_ok && let Some((new_lex, consumed)) = try_open_string(&chars, i) {
                        lex = new_lex;
                        blank(&mut blanked, &chars, i, i + consumed);
                        byte += width(i, i + consumed);
                        i += consumed;
                        continue;
                    }
                    if c == '\''
                        && let Some(next) = char_literal_end(&chars, i)
                    {
                        blank(&mut blanked, &chars, i, next);
                        byte += width(i, next);
                        i = next;
                        continue;
                    }
                    blanked.push(c);
                    byte += c.len_utf8();
                    i += 1;
                }
            }
        }

        LineCode {
            blanked,
            comment_at,
        }
    }

    /// The executable part of a line: everything from a code-context `//` on is
    /// prose, leading or trailing alike. A `//` inside a string, a raw string
    /// or a char literal is not a comment — and a quote inside a char literal
    /// (`'"'`) or an escaped quote inside a string must not shift that
    /// judgement, since a REAL trailing comment left unstripped marks an
    /// unlocked site LOCKED, the dangerous direction.
    fn code_only(line: &str) -> &str {
        match lex_line(line).comment_at {
            Some(at) => &line[..at],
            None => line,
        }
    }

    /// Quoted text is data, not a call — `providers.rs` keeps these very
    /// spellings as string literals for its own scanner. Which literal is OPEN
    /// at the match decides it, not the one character before it: a marker
    /// anywhere inside a string is data, and one after that string closes on
    /// the same line is a call.
    fn unquoted(code: &str, marker: &str) -> bool {
        lex_line(code).blanked.contains(marker)
    }

    /// An env call in code, not in a comment and not quoted.
    fn code_env_call(line: &str) -> Option<&'static str> {
        let code = code_only(line);
        ENV_CALLS
            .iter()
            .copied()
            .find(|marker| unquoted(code, marker))
    }

    /// A `lock_env()` in prose or in a string literal holds nothing, so the
    /// lock search drops exactly what [`code_env_call`] drops: text from a
    /// code-context `//` to the line's end, and the body of any string, raw
    /// string, char literal or block comment opened and closed on that line. A
    /// mention the drop misses marks an unlocked site locked and the scan goes
    /// green over the case it exists to catch.
    fn code_lock_mention(line: &str) -> bool {
        unquoted(code_only(line), "lock_env()")
    }

    /// `#[cfg(all(test, unix))]` opens test code exactly as `#[cfg(test)]`
    /// does; keying on the bare spelling leaves such a file wholly unchecked.
    /// The inner form `#![cfg(test)]` gates a whole file, so it opens the
    /// region at its own line. `test` must be its own token, or
    /// `feature = "test-doubles"` would open a region that is not one.
    fn opens_test_region(line: &str) -> bool {
        let t = line.trim_start();
        (t.starts_with("#[cfg(") || t.starts_with("#![cfg("))
            && t.match_indices("test").any(|(at, _)| {
                let before = t[..at].chars().next_back();
                let after = t[at + "test".len()..].chars().next();
                !before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '"')
                    && !after.is_some_and(|c| c.is_alphanumeric() || c == '_')
            })
    }

    fn fn_name(header: &str) -> String {
        header
            .split_once("fn ")
            .map(|(_, rest)| {
                rest.split(['(', '<', ' '])
                    .next()
                    .unwrap_or_default()
                    .to_owned()
            })
            .unwrap_or_default()
    }

    fn scan_file(path: &std::path::Path, sites: &mut Vec<Site>) {
        let src = std::fs::read_to_string(path).expect("crate source is readable");
        let lines: Vec<&str> = src.lines().collect();
        let test_start = lines.iter().position(|l| opens_test_region(l));
        let file = path
            .file_name()
            .expect("source file has a name")
            .to_string_lossy()
            .into_owned();

        for (i, line) in lines.iter().enumerate() {
            let Some(call) = code_env_call(line) else {
                continue;
            };
            let header = (0..=i)
                .rev()
                .find(|&j| {
                    let t = lines[j].trim_start();
                    !t.starts_with("//")
                        && (t.starts_with("fn ")
                            || ["pub", "unsafe", "async", "const", "extern"]
                                .iter()
                                .any(|kw| t.starts_with(kw) && t.contains(" fn ")))
                })
                .unwrap_or_else(|| panic!("{file}:{} has no enclosing fn", i + 1));
            sites.push(Site {
                file: file.clone(),
                line: i + 1,
                call,
                enclosing: fn_name(lines[header]),
                locked: lines[header..=i].iter().copied().any(code_lock_mention),
                in_test_region: test_start.is_some_and(|start| i >= start),
            });
        }
    }

    fn scan_crate() -> Vec<Site> {
        let dir = std::path::Path::new(crate::source_root::test_package_dir_str()).join("src");
        let mut sites = Vec::new();
        let mut files = 0usize;
        for entry in std::fs::read_dir(&dir).expect("src is readable") {
            let path = entry.expect("entry is readable").path();
            if path.extension().is_some_and(|e| e == "rs") {
                files += 1;
                scan_file(&path, &mut sites);
            }
        }
        // A walk that found nothing would pass every assertion below.
        assert!(files >= 16, "src shrank unexpectedly: {files} files");
        assert!(
            sites.len() >= 8,
            "the scan found almost nothing: {} sites",
            sites.len()
        );
        sites
    }

    /// A quote living inside a char literal must not flip the comment split:
    /// the trailing comment IS prose, so its lock mention is not a lock and the
    /// site reads unlocked. A bare quote count reads this backwards.
    #[test]
    fn a_char_literal_quote_before_a_trailing_comment_still_strips_the_comment() {
        let line = "let q = '\"'; // lock_env()";
        assert_eq!(code_only(line), "let q = '\"'; ");
        assert!(!code_lock_mention(line));
    }

    /// `'\''` is the other char-literal shape whose quote is not a delimiter.
    #[test]
    fn an_escaped_quote_char_literal_before_a_trailing_comment_still_strips_it() {
        let line = "let q = '\\''; // lock_env()";
        assert_eq!(code_only(line), "let q = '\\''; ");
        assert!(!code_lock_mention(line));
    }

    /// An escaped quote inside a string closes nothing, so the string's real
    /// closer is what ends it and the trailing comment is still prose.
    #[test]
    fn an_escaped_quote_inside_a_string_before_a_trailing_comment_still_strips_it() {
        let line = "let s = \"a \\\" b\"; // lock_env()";
        assert_eq!(code_only(line), "let s = \"a \\\" b\"; ");
        assert!(!code_lock_mention(line));
    }

    /// The converse direction: a `//` inside a string is data, so nothing after
    /// it may be dropped as prose.
    #[test]
    fn a_double_slash_inside_a_string_is_not_a_comment() {
        let line = "let url = \"https://example.invalid\"; let _ = url;";
        assert_eq!(code_only(line), line);
    }

    /// A single-line raw string is a literal like any other; its `//` is data.
    #[test]
    fn a_double_slash_inside_a_single_line_raw_string_is_not_a_comment() {
        let line = r##"let s = r#"a // b"#; let _ = s;"##;
        assert_eq!(code_only(line), line);
    }

    /// A block comment opened and closed on one line is prose too.
    #[test]
    fn a_lock_mention_inside_a_single_line_block_comment_is_not_a_lock() {
        assert!(!code_lock_mention("let x = 1; /* lock_env() */ let y = 2;"));
    }

    /// The whole-string case: the mention sits well inside a literal, so the
    /// character before it decides nothing and only the open literal does.
    #[test]
    fn a_lock_mention_inside_a_string_literal_is_not_a_lock() {
        assert!(!code_lock_mention(
            "let s = \"callers must lock_env() first\";"
        ));
    }

    /// Same shape through a macro argument, which is how this crate's own
    /// scanner prose is spelled.
    #[test]
    fn a_lock_mention_inside_a_concat_argument_is_not_a_lock() {
        assert!(!code_lock_mention(
            "let s = concat!(\"call \", \"lock_env() first\");"
        ));
    }

    /// Both shapes on one line: the quoted mention is data, the call after the
    /// string closes is the lock. A lock decided by parity sees this; one
    /// decided by the preceding character cannot.
    #[test]
    fn a_lock_call_after_a_closed_string_on_the_same_line_is_a_lock() {
        assert!(code_lock_mention("let _g = (\"lock_env()\", lock_env());"));
    }

    /// Any `cfg` attribute naming `test` as its own token gates test code,
    /// inner form included.
    #[test]
    fn every_cfg_attribute_naming_test_as_a_token_opens_the_region() {
        for line in [
            "#[cfg(test)]",
            "    #[cfg(all(test, unix))]",
            "#[cfg(any(test, feature = \"x\"))]",
            "#![cfg(test)]",
        ] {
            assert!(opens_test_region(line), "{line}");
        }
    }

    /// `test` inside a feature name or inside a longer word gates nothing —
    /// opening a region that is not one exempts real production code.
    #[test]
    fn a_cfg_attribute_naming_test_only_within_a_word_does_not_open_the_region() {
        for line in ["#[cfg(feature = \"test-doubles\")]", "#[cfg(latest)]"] {
            assert!(!opens_test_region(line), "{line}");
        }
    }

    #[test]
    fn no_env_call_in_test_code_runs_without_the_crate_env_lock() {
        let sites = scan_crate();
        let unlocked: Vec<&Site> = sites
            .iter()
            .filter(|s| s.in_test_region && !s.locked && !s.is_guard_internal())
            .collect();
        assert!(
            unlocked.is_empty(),
            "env access in test code outside `lock_env`: {:#?}",
            describe_all(&unlocked)
        );
    }

    #[test]
    fn the_restore_guard_is_the_only_env_mutator_in_this_crate() {
        let sites = scan_crate();
        let mutators: Vec<&Site> = sites.iter().filter(|s| s.mutates()).collect();
        let rendered = describe_all(&mutators);
        assert!(
            mutators.iter().all(|s| s.is_guard_internal()),
            "env mutation outside `RestoreVar`: {rendered:#?}"
        );
        // `overwrite`, `clear`, and both arms of `drop` — a fifth is a new
        // mutation path, and one fewer is a guard that stopped restoring.
        assert_eq!(mutators.len(), 4, "{rendered:#?}");
    }
}
