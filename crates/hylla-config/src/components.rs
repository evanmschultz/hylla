//! Host components declared as `settings.db` rows: one row per component, keyed
//! by its dotted name, holding only the fields the operator set.
//!
//! A row is SPARSE: a field it omits falls through to the shipped definition,
//! so a later change to what ships reaches every install that never touched
//! that field. Nothing is copied into a row on read.
//!
//! Each row projects onto the same cascade keypaths its resolver reads, so a
//! component's resolver is its validator and nothing here restates a domain
//! rule.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use toml::Value as Toml;

use crate::ConfigError;
use crate::board_channel::{BOARD_CHANNEL_ROW, resolve_board_channel_interval};
use crate::cascade::Cascade;
use crate::data_dir::{DB_PATH_KEY, GDD_WAL_DIR_KEY, PDFIUM_LIB_PATH_KEY, declared_non_blank_path};
use crate::ingest_wait::{INGEST_WAIT_ROW, resolve_ingest_wait};
use crate::layers::Layer;
use crate::notify::resolve_notify_config;
use crate::pdf_gate::resolve_pdf_gate_caps;
use crate::provenance::Provenance;

/// The `settings.db` row key holding the notification sink.
pub const NOTIFY_ROW: &str = "notify";

/// The notify component's shipped definition, as a row. Locked equal to
/// [`crate::NOTIFY_DEFAULTS_TOML`] by test, since the cascade folds that in.
pub const NOTIFY_SHIPPED_JSON: &str = r#"{"enabled":false}"#;

/// Who a component belongs to. Data for the owner/children model; only the
/// host owns components today.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentOwner {
    /// The Hylla host process itself.
    Host,
}

/// One row projected onto its cascade keypaths.
type Values = Vec<(String, Toml)>;

/// One registered component: its row key, fields, shipped definition and the
/// resolver that validates it.
#[derive(Debug)]
pub struct Component {
    /// Row key and cascade prefix.
    pub key: &'static str,
    /// Every field a row may hold.
    pub fields: &'static [&'static str],
    /// The shipped definition as JSON; `None` when nothing ships.
    pub shipped: Option<&'static str>,
    /// Who owns the component.
    pub owner: ComponentOwner,
    /// Components nested under this one.
    pub children: &'static [&'static str],
    canonical: fn(&str, &Json) -> Result<Json, ConfigError>,
    project: fn(&str, &Json) -> Result<Values, ConfigError>,
    validate: fn(&Cascade) -> Result<(), ConfigError>,
}

impl Component {
    /// The row, parsed and re-serialized so it holds only the set fields.
    ///
    /// # Errors
    /// [`ConfigError::InvalidSettingsRow`] for an unknown field or a wrong type.
    pub fn canonical(&self, value: &Json) -> Result<Json, ConfigError> {
        (self.canonical)(self.key, value)
    }

    /// The row as typed values at its cascade keypaths.
    ///
    /// # Errors
    /// As [`Self::canonical`].
    pub fn project(&self, value: &Json) -> Result<Vec<(String, Toml)>, ConfigError> {
        (self.project)(self.key, value)
    }

    /// Runs the component's resolver over `cascade`.
    ///
    /// # Errors
    /// Whatever the resolver refuses, naming the key.
    pub fn validate(&self, cascade: &Cascade) -> Result<(), ConfigError> {
        (self.validate)(cascade)
    }

    /// The dotted cascade key of one field.
    pub fn keypath(&self, field: &str) -> String {
        format!("{}.{field}", self.key)
    }
}

/// A sparse row type: every field optional, unknown fields refused, and the
/// field list the registry advertises taken from the struct itself so the two
/// cannot drift.
macro_rules! sparse_row {
    (
        $(#[$meta:meta])*
        $name:ident {
            $( $(#[$fmeta:meta])* $field:ident : $ty:ty ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct $name {
            $(
                $(#[$fmeta])*
                #[serde(default, skip_serializing_if = "Option::is_none")]
                pub $field: Option<$ty>,
            )*
        }

        impl $name {
            /// Every field a row may hold, in declaration order.
            pub const FIELDS: &'static [&'static str] = &[$(stringify!($field)),*];
        }
    };
}

sparse_row! {
    /// The notification sink row. Types match what [`resolve_notify_config`] reads.
    NotifyRow {
        /// Turns the sink on.
        enabled: bool,
        /// Wire format.
        kind: String,
        /// Where the alert is POSTed.
        url: String,
        /// NAME of the env var holding a bearer token; never the token.
        token_env_var: String,
        /// Whole-request bound; `i64` so `<= 0` is a keyed refusal.
        timeout_ms: i64,
        /// Connect bound, same contract.
        connect_timeout_ms: i64,
        /// The APNs topic: the phone app's bundle id.
        apns_topic: String,
        /// NAME of the env var holding the Apple team id; never the id.
        apns_team_id_env_var: String,
        /// NAME of the env var holding the APNs key id; never the id.
        apns_key_id_env_var: String,
        /// NAME of the env var holding the `.p8` key's path; never the key.
        apns_key_path_env_var: String,
    }
}

sparse_row! {
    /// The board-channel cadence row.
    BoardChannelRow {
        /// Time between two `work.db` checks.
        poll_interval_ms: i64,
    }
}

/// The `settings.db` row key holding the PDF gate caps.
pub const PDF_GATE_ROW: &str = "doc.pdf_gate";

/// The PDF gate caps' shipped definition, as a row. Locked equal to
/// [`crate::PDF_GATE_DEFAULTS_TOML`] by test, since the cascade folds that in.
pub const PDF_GATE_SHIPPED_JSON: &str = r#"{"max_file_bytes":268435456,"max_object_count":1000000,"max_nesting_depth":32,"max_decompression_ratio":100,"max_total_decompressed":1073741824,"max_pages":10000}"#;

sparse_row! {
    /// The PDF gate caps row. `i64` so a zero or negative value reaches
    /// [`resolve_pdf_gate_caps`] and is refused there by name.
    PdfGateRow {
        /// Raw file size, bytes.
        max_file_bytes: i64,
        /// Indirect-object count.
        max_object_count: i64,
        /// Array/dictionary nesting depth.
        max_nesting_depth: i64,
        /// Per-stream expansion ratio.
        max_decompression_ratio: i64,
        /// Running decompressed-byte budget.
        max_total_decompressed: i64,
        /// Page count.
        max_pages: i64,
    }
}

/// The ingest wait's shipped definition, as a row. Locked equal to
/// [`crate::INGEST_WAIT_DEFAULTS_TOML`] by test, since the cascade folds that in.
pub const INGEST_WAIT_SHIPPED_JSON: &str = r#"{"timeout_ms":1800000}"#;

sparse_row! {
    /// The ingest wait row. `i64` so a zero or negative value reaches
    /// [`resolve_ingest_wait`] and is refused there by name.
    IngestWaitRow {
        /// How long the app waits for one ingest to answer, ms.
        timeout_ms: i64,
    }
}

/// The `settings.db` row key holding the weighted-graph rerank tuning.
pub const WEIGHTS_ROW: &str = "weights";

/// The rerank tuning's shipped definition. Locked equal to
/// [`crate::WEIGHTS_DEFAULTS_TOML`] by test.
pub const WEIGHTS_SHIPPED_JSON: &str = r#"{"veracity_weight":1.0,"activation_weight":0.5,"ucb_c":1.4142135623730951,"decay_half_life_snapshots":30.0,"decay_floor":0.1,"base_scale":10.0,"relevance_half_saturation":10.0,"explore_tail_fraction":0.25,"retrieve_depth":3.0}"#;

sparse_row! {
    /// The rerank tuning row; each value's domain is the resolver's.
    WeightsRow {
        /// Blend weight of the veracity factor.
        veracity_weight: f64,
        /// Blend weight of the activation factor.
        activation_weight: f64,
        /// UCB exploration coefficient.
        ucb_c: f64,
        /// Activation decay half-life, in snapshots.
        decay_half_life_snapshots: f64,
        /// Floor activation decay never falls below.
        decay_floor: f64,
        /// Top of the shared range every leg is normalised into.
        base_scale: f64,
        /// Relevance that normalises to half of `base_scale`.
        relevance_half_saturation: f64,
        /// Share of served positions reserved for exploration.
        explore_tail_fraction: f64,
        /// Multiple of `k` the vector leg retrieves before ranking.
        retrieve_depth: f64,
    }
}

/// The `settings.db` row key holding the embedding batch bounds every model
/// without its own falls back to.
pub const EMBED_BATCH_ROW: &str = "embeddings.batch";

/// The batch bounds' shipped definition. Locked equal to
/// [`crate::EMBED_BATCH_DEFAULTS_TOML`] by test.
pub const EMBED_BATCH_SHIPPED_JSON: &str =
    r#"{"max_batch_tokens":300000,"max_batch_items":2048,"max_batch_bytes":1200000}"#;

sparse_row! {
    /// The embedding batch bounds row.
    EmbedBatchRow {
        /// Tokens in one request.
        max_batch_tokens: i64,
        /// Inputs in one request.
        max_batch_items: i64,
        /// Bytes in one request body.
        max_batch_bytes: i64,
    }
}

/// The flow definition as shipped. Locked equal to
/// [`crate::EMBED_FLOW_DEFAULTS_TOML`] by test.
pub const EMBED_FLOW_SHIPPED_JSON: &str = r#"{"max_in_flight":8,"pressure":["status_429","status_503","status_402_with_retry_after","descriptors_exhausted"],"on_pressure_multiply":0.5,"on_pressure_add":0,"on_success_multiply":1.0,"on_success_add":1,"wait_initial_ms":500,"wait_multiplier":2.0,"wait_max_ms":30000,"total_wait_ms":300000}"#;

sparse_row! {
    /// The embedding flow row: requests in flight and their back-off.
    EmbedFlowRow {
        /// Requests in flight at once.
        max_in_flight: i64,
        /// Causes counted as pressure. A list replaces the shipped list whole.
        pressure: Vec<String>,
        /// Factor the limit is multiplied by on pressure.
        on_pressure_multiply: f64,
        /// Step added to the limit on pressure.
        on_pressure_add: i64,
        /// Factor the limit is multiplied by on success.
        on_success_multiply: f64,
        /// Step added to the limit on success.
        on_success_add: i64,
        /// The first wait without `Retry-After`, ms.
        wait_initial_ms: i64,
        /// Growth per further attempt.
        wait_multiplier: f64,
        /// The longest single wait, ms.
        wait_max_ms: i64,
        /// The most one call waits in total, ms.
        total_wait_ms: i64,
    }
}

/// The `settings.db` row key holding board write-embedding bounds.
pub const BOARD_WRITE_EMBEDDINGS_ROW: &str = "board.write_embeddings";

sparse_row! {
    /// Resource bounds shared by a host's board writers.
    BoardWriteEmbeddingsRow {
        /// Concurrent embedding attempts.
        concurrency: i64,
        /// Whole-attempt deadline in milliseconds.
        timeout_ms: i64,
        /// Items processed before renewing durable ownership.
        batch_items: i64,
        /// Delay between durable retry turns in milliseconds.
        retry_interval_ms: i64,
    }
}

/// The `settings.db` row key holding the workflow runner's bounds.
pub const WORKFLOW_RUN_ROW: &str = "workflow.run";

/// The workflow runner's shipped bounds. Locked equal to
/// [`crate::WORKFLOW_RUN_DEFAULTS_TOML`] by test.
pub const WORKFLOW_RUN_SHIPPED_JSON: &str = r#"{"spawn_concurrency":4,"step_concurrency":8,"emitter_capacity":1024,"max_retries":0,"base_backoff_ms":50,"max_backoff_ms":5000,"upstream_probe_ms":10000}"#;

sparse_row! {
    /// The workflow runner's bounds row.
    WorkflowRunRow {
        /// Concurrent harness spawns.
        spawn_concurrency: i64,
        /// Concurrent scheduled steps.
        step_concurrency: i64,
        /// Event emitter buffer.
        emitter_capacity: i64,
        /// Retries per step.
        max_retries: i64,
        /// Sleep before the first retry.
        base_backoff_ms: i64,
        /// Ceiling on any single sleep.
        max_backoff_ms: i64,
        /// Bound on the upstream tools probe.
        upstream_probe_ms: i64,
    }
}

/// The `settings.db` row key holding the write-contention policy.
pub const STORAGE_WRITE_ROW: &str = "storage.write";

/// The write-contention policy as shipped. Locked equal to
/// [`crate::STORAGE_WRITE_DEFAULTS_TOML`] by test.
pub const STORAGE_WRITE_SHIPPED_JSON: &str =
    r#"{"busy_timeout_ms":5000,"max_attempts":8,"base_backoff_ms":10,"max_backoff_ms":500}"#;

sparse_row! {
    /// The write-contention policy row. `settings.db` itself always opens
    /// under the shipped policy, since the row lives inside it.
    StorageWriteRow {
        /// SQLite's in-statement lock wait.
        busy_timeout_ms: i64,
        /// Fresh-transaction attempts, the first included.
        max_attempts: i64,
        /// Sleep before the second attempt.
        base_backoff_ms: i64,
        /// Ceiling on any single sleep.
        max_backoff_ms: i64,
    }
}

/// The `settings.db` row key holding root-admission policy for later operations.
pub const STORAGE_ADMISSION_ROW: &str = "storage.admission";

/// Bootstrap admission uses shipped layers because this row is inside the root.
pub const STORAGE_ADMISSION_SHIPPED_JSON: &str = r#"{"wait_ms":5000,"retry_ms":50}"#;

sparse_row! {
    /// Root-admission policy for operations after bootstrap.
    StorageAdmissionRow {
        /// Total wait for root admission.
        wait_ms: i64,
        /// Delay between admission attempts.
        retry_ms: i64,
    }
}

/// The `settings.db` row key holding the content-split size.
pub const SPLIT_ROW: &str = "ingest.split";

/// The split size as shipped. Locked equal to [`crate::SPLIT_DEFAULTS_TOML`].
pub const SPLIT_SHIPPED_JSON: &str = r#"{"max_chars":4000}"#;

sparse_row! {
    /// The content-split size row.
    SplitRow {
        /// Characters in one unit before it splits.
        max_chars: i64,
    }
}

/// The `settings.db` row key holding the board's text limits.
pub const WORK_LIMITS_ROW: &str = "work.limits";

/// The board's text limits as shipped. Locked equal to
/// [`crate::WORK_LIMITS_DEFAULTS_TOML`] by test.
pub const WORK_LIMITS_SHIPPED_JSON: &str =
    r#"{"title_max_chars":200,"body_max_chars":20000,"key_max_chars":200}"#;

sparse_row! {
    /// The board's text limits row.
    WorkLimitsRow {
        /// Characters in a title.
        title_max_chars: i64,
        /// Characters in a body.
        body_max_chars: i64,
        /// Characters in a caller-chosen key.
        key_max_chars: i64,
    }
}

/// The `settings.db` row key holding the vector search declaration. Nothing
/// ships: with no row, search is exact.
pub const VECTOR_SEARCH_ROW: &str = "search.vector";

sparse_row! {
    /// The vector search row; [`crate::resolve_vector_search`] refuses an
    /// approximate declaration missing a parameter, and a parameter without one.
    VectorSearchRow {
        /// `exact` or `approximate`.
        mode: String,
        /// Index rows spent before filtering.
        candidates: i64,
        /// Index search list size.
        search_l: i64,
        /// Index insert list size.
        insert_l: i64,
        /// Neighbours kept per index node.
        max_neighbors: i64,
        /// Index pruning factor.
        alpha: f64,
        /// Neighbour compression.
        compress_neighbors: String,
    }
}

/// The `settings.db` row key holding the GDD write-ahead log root and commit
/// identity. Nothing ships: the log root defaults under the data root, and
/// with no identity a commit is refused.
pub const GDD_ROW: &str = "gdd";

sparse_row! {
    /// The GDD row.
    GddRow {
        /// Where the write-ahead logs live.
        wal_dir: String,
        /// Name promoted commits carry.
        commit_name: String,
        /// Email promoted commits carry.
        commit_email: String,
    }
}

/// The `settings.db` row key holding where the PDF reader library is.
pub const DOC_ROW: &str = "doc";

sparse_row! {
    /// The document reader row.
    DocRow {
        /// The pdfium library ingest binds to read PDFs.
        pdfium_lib_path: String,
    }
}

/// The `settings.db` row key holding where the corpus database lives. It moves
/// the corpus only; `settings.db` and every other file stay under the root.
pub const STORAGE_ROW: &str = "storage";

sparse_row! {
    /// The corpus location row; `:memory:` opens an in-process corpus.
    StorageRow {
        /// The corpus database file.
        db_path: String,
    }
}

/// The `settings.db` row key holding the file explorer's guarded locations.
pub const EXPLORER_ROW: &str = "explorer";

/// The explorer's shipped definition on this operating system, as a row.
/// Locked equal to [`crate::EXPLORER_DEFAULTS_TOML`] by test, since the
/// cascade folds that in.
#[cfg(target_os = "macos")]
pub const EXPLORER_SHIPPED_JSON: &str = r#"{"protected_paths":["~/Pictures","~/Music","~/Movies","~/Library","~/Desktop","~/Documents","~/Downloads","~/Library/Mobile Documents","~/Library/CloudStorage"],"protected_bundle_suffixes":[".photoslibrary",".musiclibrary"]}"#;

/// The explorer's shipped definition on this operating system, as a row.
#[cfg(not(target_os = "macos"))]
pub const EXPLORER_SHIPPED_JSON: &str = r#"{"protected_paths":[],"protected_bundle_suffixes":[]}"#;

sparse_row! {
    /// The explorer row. A list replaces the shipped list whole.
    ExplorerRow {
        /// Folders treated as opaque: absolute or `~/`-relative.
        protected_paths: Vec<String>,
        /// Bundle name suffixes treated as opaque, each dot-prefixed.
        protected_bundle_suffixes: Vec<String>,
    }
}

const EXPLORER: Component = Component {
    key: EXPLORER_ROW,
    fields: ExplorerRow::FIELDS,
    shipped: Some(EXPLORER_SHIPPED_JSON),
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<ExplorerRow>,
    project: project_row::<ExplorerRow>,
    validate: |cascade| crate::resolve_explorer_protection(cascade).map(drop),
};

const NOTIFY: Component = Component {
    key: NOTIFY_ROW,
    fields: NotifyRow::FIELDS,
    shipped: Some(NOTIFY_SHIPPED_JSON),
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<NotifyRow>,
    project: project_row::<NotifyRow>,
    validate: |cascade| resolve_notify_config(cascade).map(drop),
};

const BOARD_CHANNEL: Component = Component {
    key: BOARD_CHANNEL_ROW,
    fields: BoardChannelRow::FIELDS,
    shipped: None,
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<BoardChannelRow>,
    project: project_row::<BoardChannelRow>,
    validate: |cascade| resolve_board_channel_interval(cascade).map(drop),
};

const PDF_GATE: Component = Component {
    key: PDF_GATE_ROW,
    fields: PdfGateRow::FIELDS,
    shipped: Some(PDF_GATE_SHIPPED_JSON),
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<PdfGateRow>,
    project: project_row::<PdfGateRow>,
    validate: |cascade| resolve_pdf_gate_caps(cascade).map(drop),
};

const INGEST_WAIT: Component = Component {
    key: INGEST_WAIT_ROW,
    fields: IngestWaitRow::FIELDS,
    shipped: Some(INGEST_WAIT_SHIPPED_JSON),
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<IngestWaitRow>,
    project: project_row::<IngestWaitRow>,
    validate: |cascade| resolve_ingest_wait(cascade).map(drop),
};

const WEIGHTS: Component = Component {
    key: WEIGHTS_ROW,
    fields: WeightsRow::FIELDS,
    shipped: Some(WEIGHTS_SHIPPED_JSON),
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<WeightsRow>,
    project: project_row::<WeightsRow>,
    validate: |cascade| crate::resolve_weights_config(cascade).map(drop),
};

const EMBED_BATCH: Component = Component {
    key: EMBED_BATCH_ROW,
    fields: EmbedBatchRow::FIELDS,
    shipped: Some(EMBED_BATCH_SHIPPED_JSON),
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<EmbedBatchRow>,
    project: project_row::<EmbedBatchRow>,
    validate: crate::batch_budget::validate_batch_definition,
};

const EMBED_FLOW: Component = Component {
    key: crate::EMBED_FLOW_ROW,
    fields: EmbedFlowRow::FIELDS,
    shipped: Some(EMBED_FLOW_SHIPPED_JSON),
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<EmbedFlowRow>,
    project: project_row::<EmbedFlowRow>,
    validate: |cascade| crate::resolve_embed_flow(cascade).map(drop),
};

const BOARD_WRITE_EMBEDDINGS: Component = Component {
    key: BOARD_WRITE_EMBEDDINGS_ROW,
    fields: BoardWriteEmbeddingsRow::FIELDS,
    shipped: Some(
        r#"{"concurrency":4,"timeout_ms":30000,"batch_items":64,"retry_interval_ms":1000}"#,
    ),
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<BoardWriteEmbeddingsRow>,
    project: project_row::<BoardWriteEmbeddingsRow>,
    validate: |cascade| {
        let _: crate::Resolved<std::num::NonZeroUsize> =
            cascade.resolve("board.write_embeddings.concurrency")?;
        let _: crate::Resolved<std::num::NonZeroU64> =
            cascade.resolve("board.write_embeddings.timeout_ms")?;
        let _: crate::Resolved<std::num::NonZeroUsize> =
            cascade.resolve("board.write_embeddings.batch_items")?;
        let _: crate::Resolved<std::num::NonZeroU64> =
            cascade.resolve("board.write_embeddings.retry_interval_ms")?;
        Ok(())
    },
};

const WORKFLOW_RUN: Component = Component {
    key: WORKFLOW_RUN_ROW,
    fields: WorkflowRunRow::FIELDS,
    shipped: Some(WORKFLOW_RUN_SHIPPED_JSON),
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<WorkflowRunRow>,
    project: project_row::<WorkflowRunRow>,
    validate: |cascade| crate::resolve_workflow_run_bounds(cascade).map(drop),
};

const STORAGE_WRITE: Component = Component {
    key: STORAGE_WRITE_ROW,
    fields: StorageWriteRow::FIELDS,
    shipped: Some(STORAGE_WRITE_SHIPPED_JSON),
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<StorageWriteRow>,
    project: project_row::<StorageWriteRow>,
    validate: |cascade| crate::resolve_storage_write_contention(cascade).map(drop),
};

const STORAGE_ADMISSION: Component = Component {
    key: STORAGE_ADMISSION_ROW,
    fields: StorageAdmissionRow::FIELDS,
    shipped: Some(STORAGE_ADMISSION_SHIPPED_JSON),
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<StorageAdmissionRow>,
    project: project_row::<StorageAdmissionRow>,
    validate: |cascade| crate::resolve_root_admission(cascade).map(drop),
};

const SPLIT: Component = Component {
    key: SPLIT_ROW,
    fields: SplitRow::FIELDS,
    shipped: Some(SPLIT_SHIPPED_JSON),
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<SplitRow>,
    project: project_row::<SplitRow>,
    validate: |cascade| crate::resolve_split_max_chars(cascade).map(drop),
};

const WORK_LIMITS: Component = Component {
    key: WORK_LIMITS_ROW,
    fields: WorkLimitsRow::FIELDS,
    shipped: Some(WORK_LIMITS_SHIPPED_JSON),
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<WorkLimitsRow>,
    project: project_row::<WorkLimitsRow>,
    validate: |cascade| crate::resolve_work_limits(cascade).map(drop),
};

const VECTOR_SEARCH: Component = Component {
    key: VECTOR_SEARCH_ROW,
    fields: VectorSearchRow::FIELDS,
    shipped: None,
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<VectorSearchRow>,
    project: project_row::<VectorSearchRow>,
    validate: |cascade| crate::resolve_vector_search(cascade).map(drop),
};

const GDD: Component = Component {
    key: GDD_ROW,
    fields: GddRow::FIELDS,
    shipped: None,
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<GddRow>,
    project: project_row::<GddRow>,
    validate: |cascade| {
        crate::resolve_git_identity(cascade)?;
        declared_non_blank_path(cascade, GDD_WAL_DIR_KEY).map(drop)
    },
};

const DOC: Component = Component {
    key: DOC_ROW,
    fields: DocRow::FIELDS,
    shipped: None,
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<DocRow>,
    project: project_row::<DocRow>,
    validate: |cascade| declared_non_blank_path(cascade, PDFIUM_LIB_PATH_KEY).map(drop),
};

const STORAGE: Component = Component {
    key: STORAGE_ROW,
    fields: StorageRow::FIELDS,
    shipped: None,
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<StorageRow>,
    project: project_row::<StorageRow>,
    validate: |cascade| declared_non_blank_path(cascade, DB_PATH_KEY).map(drop),
};

/// Every registered component.
pub const COMPONENTS: &[Component] = &[
    NOTIFY,
    BOARD_CHANNEL,
    PDF_GATE,
    INGEST_WAIT,
    WEIGHTS,
    EMBED_BATCH,
    EMBED_FLOW,
    BOARD_WRITE_EMBEDDINGS,
    WORKFLOW_RUN,
    STORAGE_WRITE,
    STORAGE_ADMISSION,
    SPLIT,
    WORK_LIMITS,
    VECTOR_SEARCH,
    GDD,
    DOC,
    STORAGE,
    EXPLORER,
];

/// The component stored under `key`, if one is registered.
pub fn component(key: &str) -> Option<&'static Component> {
    COMPONENTS.iter().find(|c| c.key == key)
}

fn invalid(key: &str, detail: impl ToString) -> ConfigError {
    ConfigError::InvalidSettingsRow {
        key: key.to_owned(),
        detail: detail.to_string(),
    }
}

fn parse<T: DeserializeOwned>(key: &str, value: &Json) -> Result<T, ConfigError> {
    serde_json::from_value(value.clone()).map_err(|err| invalid(key, err))
}

fn canonical<T: DeserializeOwned + Serialize>(
    key: &str,
    value: &Json,
) -> Result<Json, ConfigError> {
    let row: T = parse(key, value)?;
    serde_json::to_value(&row).map_err(|err| invalid(key, err))
}

/// Every set field of the typed row at `<key>.<field>`, its JSON type kept: a
/// string that looks like a number stays a string, and a list stays a list.
fn project_row<T: DeserializeOwned + Serialize>(
    key: &str,
    value: &Json,
) -> Result<Values, ConfigError> {
    let Json::Object(fields) = canonical::<T>(key, value)? else {
        return Err(invalid(key, "expected a JSON object"));
    };
    fields
        .into_iter()
        .map(|(field, v)| Ok((format!("{key}.{field}"), to_toml(key, v)?)))
        .collect()
}

/// A row value as the cascade holds it. JSON `null` never reaches here: an
/// unset field is skipped when the typed row serializes.
fn to_toml(key: &str, value: Json) -> Result<Toml, ConfigError> {
    Ok(match value {
        Json::Null => return Err(invalid(key, "a field holds null")),
        Json::Bool(b) => Toml::Boolean(b),
        Json::Number(n) => match (n.as_i64(), n.as_f64()) {
            (Some(i), _) => Toml::Integer(i),
            (None, Some(f)) if n.is_f64() => Toml::Float(f),
            _ => {
                return Err(invalid(
                    key,
                    format!("{n} does not fit a signed 64-bit integer"),
                ));
            }
        },
        Json::String(s) => Toml::String(s),
        Json::Array(items) => Toml::Array(
            items
                .into_iter()
                .map(|v| to_toml(key, v))
                .collect::<Result<_, _>>()?,
        ),
        Json::Object(map) => Toml::Table(
            map.into_iter()
                .map(|(k, v)| Ok((k, to_toml(key, v)?)))
                .collect::<Result<_, ConfigError>>()?,
        ),
    })
}

/// The layer every registered component row projects into, provenance
/// `Settings(<row key>)`. Rows under unregistered keys are not components and
/// are skipped.
///
/// # Errors
/// [`ConfigError::InvalidSettingsRow`] naming the first malformed row.
pub fn component_layer<I>(rows: I) -> Result<Layer, ConfigError>
where
    I: IntoIterator<Item = (String, Json)>,
{
    let mut projected = Vec::new();
    for (key, value) in rows {
        if let Some(component) = component(&key) {
            projected.push((key, component.project(&value)?));
        }
    }
    Ok(Layer::from_row_values(projected))
}

/// Applies `patch` over `stored` field by field; a `null` removes the field.
///
/// # Errors
/// [`ConfigError::InvalidSettingsRow`] when either side is not a JSON object.
pub fn merge_row(key: &str, stored: Option<&Json>, patch: &Json) -> Result<Json, ConfigError> {
    let not_object = || invalid(key, "expected a JSON object");
    let mut merged = match stored {
        Some(Json::Object(map)) => map.clone(),
        Some(_) => return Err(not_object()),
        None => serde_json::Map::new(),
    };
    let Json::Object(patch) = patch else {
        return Err(not_object());
    };
    for (field, value) in patch {
        if value.is_null() {
            merged.remove(field);
        } else {
            merged.insert(field.clone(), value.clone());
        }
    }
    Ok(Json::Object(merged))
}

/// One cascade key as resolved: value and the layer that set it, or neither.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedField {
    /// Dotted cascade key.
    pub key: String,
    /// Resolved value; `None` when no layer declares it.
    pub value: Option<Json>,
    /// Layer that set it; `None` when no layer declares it.
    pub provenance: Option<Provenance>,
}

/// Resolves each of `keys` through `cascade`, keeping provenance.
///
/// # Errors
/// [`ConfigError::InvalidSettingsRow`] when a value cannot be rendered as JSON.
pub fn resolve_keys<I>(cascade: &Cascade, keys: I) -> Result<Vec<ResolvedField>, ConfigError>
where
    I: IntoIterator<Item = String>,
{
    let mut out = Vec::new();
    for key in keys {
        let (value, provenance) = match cascade.resolve_raw(&key) {
            Ok(raw) => (
                Some(serde_json::to_value(&raw.value).map_err(|err| invalid(&key, err))?),
                Some(raw.provenance),
            ),
            Err(ConfigError::MissingKey(_)) => (None, None),
            Err(err) => return Err(err),
        };
        out.push(ResolvedField {
            key,
            value,
            provenance,
        });
    }
    Ok(out)
}

/// Each registered component's fields, resolved.
///
/// # Errors
/// As [`resolve_keys`].
pub fn resolve_components(
    cascade: &Cascade,
) -> Result<BTreeMap<&'static str, Vec<ResolvedField>>, ConfigError> {
    COMPONENTS
        .iter()
        .map(|c| {
            resolve_keys(cascade, c.fields.iter().map(|f| c.keypath(f)))
                .map(|fields| (c.key, fields))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board_channel::BOARD_CHANNEL_POLL_INTERVAL_MS_KEY;
    use crate::notify::{
        NOTIFY_DEFAULTS_TOML, NOTIFY_TIMEOUT_MS_KEY, NOTIFY_URL_KEY, NotifyConfig,
    };
    use serde_json::json;

    fn shipped() -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(NOTIFY_DEFAULTS_TOML).expect("shipped"));
        c
    }

    fn every_shipped() -> Cascade {
        let mut c = Cascade::new();
        crate::push_shipped_defaults(&mut c).expect("shipped");
        c
    }

    fn over_rows(rows: &[(&str, Json)]) -> Cascade {
        let mut c = shipped();
        c.push(
            component_layer(rows.iter().map(|(k, v)| ((*k).to_owned(), v.clone())))
                .expect("rows project"),
        );
        c
    }

    fn over_every_shipped(rows: &[(&str, Json)]) -> Cascade {
        let mut c = every_shipped();
        c.push(
            component_layer(rows.iter().map(|(k, v)| ((*k).to_owned(), v.clone())))
                .expect("rows project"),
        );
        c
    }

    fn full_notify() -> Json {
        json!({"enabled": true, "kind": "ntfy,apns", "url": "https://ntfy.example/123",
               "token_env_var": "NTFY_TOKEN", "timeout_ms": 5000, "connect_timeout_ms": 3000,
               "apns_topic": "io.hylla.mobile", "apns_team_id_env_var": "APPLE_DEVELOPMENT_TEAM",
               "apns_key_id_env_var": "APNS_KEY_ID", "apns_key_path_env_var": "APNS_KEY_PATH"})
    }

    /// Every component's shipped JSON resolves to exactly what the shipped
    /// TOML resolves to, so a row reset to its shipped definition changes
    /// nothing, and the two copies cannot drift.
    #[test]
    fn every_shipped_json_matches_the_shipped_toml() {
        let from_toml = resolve_components(&every_shipped()).unwrap();
        let mut from_json = Cascade::new();
        from_json.push(
            component_layer(COMPONENTS.iter().filter_map(|c| {
                c.shipped
                    .map(|s| (c.key.to_owned(), serde_json::from_str(s).expect("json")))
            }))
            .unwrap(),
        );
        let from_json = resolve_components(&from_json).unwrap();
        let mut compared = 0;
        for c in COMPONENTS.iter().filter(|c| c.shipped.is_some()) {
            let values = |m: &BTreeMap<&str, Vec<ResolvedField>>| {
                m[c.key].iter().map(|f| f.value.clone()).collect::<Vec<_>>()
            };
            assert_eq!(values(&from_toml), values(&from_json), "{}", c.key);
            compared += 1;
        }
        assert_eq!(
            compared, 13,
            "a component gained or lost its shipped definition"
        );
    }

    /// Every key Hylla ships a value for is a field of a registered component,
    /// so a user can change every shipped value through a row.
    #[test]
    fn every_shipped_key_is_declarable_by_a_row() {
        let declarable: std::collections::BTreeSet<String> = COMPONENTS
            .iter()
            .flat_map(|c| c.fields.iter().map(|f| c.keypath(f)))
            .collect();
        for key in every_shipped().keys_with_prefix("") {
            assert!(
                declarable.contains(&key),
                "{key} ships but no row can change it"
            );
        }
    }

    /// A shipped component with a row reset to its shipped JSON validates.
    #[test]
    fn every_shipped_definition_passes_its_own_validator() {
        for c in COMPONENTS.iter().filter(|c| c.shipped.is_some()) {
            let row: Json = serde_json::from_str(c.shipped.unwrap()).unwrap();
            assert_eq!(c.canonical(&row).unwrap(), row, "{}", c.key);
            c.validate(&over_every_shipped(&[(c.key, row)]))
                .unwrap_or_else(|e| panic!("{}: {e}", c.key));
        }
    }

    #[test]
    fn a_row_projects_every_field_with_its_row_as_provenance() {
        let c = over_rows(&[(NOTIFY_ROW, full_notify())]);
        let NotifyConfig::Enabled(sink) = resolve_notify_config(&c).unwrap() else {
            panic!("the row enabled it");
        };
        let ntfy = sink.ntfy.expect("the row declared ntfy");
        let apns = sink.apns.expect("the row declared apns");
        assert_eq!(sink.timeout_ms.value.get(), 5000);
        assert_eq!(sink.connect_timeout_ms.value.get(), 3000);
        assert_eq!(ntfy.url.provenance, Provenance::Settings(NOTIFY_ROW.into()));
        assert_eq!(
            ntfy.token_env_var.map(|t| t.value.as_str().to_owned()),
            Some("NTFY_TOKEN".to_owned())
        );
        assert_eq!(
            (
                apns.topic.value.as_str(),
                apns.team_id_env_var.value.as_str(),
                apns.key_id_env_var.value.as_str(),
                apns.key_path_env_var.value.as_str(),
                apns.topic.provenance,
            ),
            (
                "io.hylla.mobile",
                "APPLE_DEVELOPMENT_TEAM",
                "APNS_KEY_ID",
                "APNS_KEY_PATH",
                Provenance::Settings(NOTIFY_ROW.into())
            )
        );
    }

    #[test]
    fn a_numeric_looking_string_stays_a_string() {
        let c = over_rows(&[(NOTIFY_ROW, json!({"kind": "123", "url": "456"}))]);
        assert_eq!(
            c.resolve::<String>("notify.kind").unwrap().value,
            "123".to_owned()
        );
        assert_eq!(c.resolve::<String>(NOTIFY_URL_KEY).unwrap().value, "456");
    }

    #[test]
    fn a_sparse_row_leaves_the_shipped_fields_shipped() {
        let c = over_rows(&[(NOTIFY_ROW, json!({"timeout_ms": 10}))]);
        let got = resolve_components(&c).unwrap();
        let field = |k: &str| got[NOTIFY_ROW].iter().find(|f| f.key == k).unwrap().clone();
        assert_eq!(
            field("notify.enabled").provenance,
            Some(Provenance::Default)
        );
        assert_eq!(
            field(NOTIFY_TIMEOUT_MS_KEY).provenance,
            Some(Provenance::Settings(NOTIFY_ROW.into()))
        );
        assert_eq!(field(NOTIFY_URL_KEY).value, None);
    }

    #[test]
    fn a_board_channel_row_declares_the_interval() {
        let c = over_rows(&[(BOARD_CHANNEL_ROW, json!({"poll_interval_ms": 2000}))]);
        assert_eq!(
            resolve_board_channel_interval(&c).unwrap(),
            std::time::Duration::from_secs(2)
        );
        let resolved = c
            .resolve::<i64>(BOARD_CHANNEL_POLL_INTERVAL_MS_KEY)
            .unwrap();
        assert_eq!(
            resolved.provenance,
            Provenance::Settings(BOARD_CHANNEL_ROW.into())
        );
    }

    #[test]
    fn unknown_fields_and_wrong_types_are_refused_naming_the_row() {
        for (key, bad) in [
            (NOTIFY_ROW, json!({"urll": "x"})),
            (NOTIFY_ROW, json!({"timeout_ms": "5000"})),
            (BOARD_CHANNEL_ROW, json!({"enabled": true})),
            (BOARD_CHANNEL_ROW, json!({"author": "orchestrator"})),
            (WEIGHTS_ROW, json!({"ucb": 1.0})),
            (WEIGHTS_ROW, json!({"ucb_c": "1.0"})),
            (STORAGE_WRITE_ROW, json!({"max_attempts": 2.5})),
            (GDD_ROW, json!({"wal": "/x"})),
            (STORAGE_ROW, json!({"db_path": 3})),
            (VECTOR_SEARCH_ROW, json!({"mode": 1})),
        ] {
            let err = component_layer([(key.to_owned(), bad.clone())]).unwrap_err();
            assert!(
                matches!(&err, ConfigError::InvalidSettingsRow { key: k, .. } if k == key),
                "{bad}: {err:?}"
            );
        }
    }

    #[test]
    fn unregistered_rows_are_not_components() {
        let layer = component_layer([("models.embed_content".to_owned(), json!({"x": 1}))])
            .expect("skipped");
        assert_eq!(layer.keys().count(), 0);
    }

    #[test]
    fn validation_is_the_resolver() {
        let mut row = full_notify();
        row["timeout_ms"] = json!(0);
        let err = component(NOTIFY_ROW)
            .unwrap()
            .validate(&over_rows(&[(NOTIFY_ROW, row)]))
            .unwrap_err();
        assert!(
            matches!(&err, ConfigError::InvalidCap { key, .. } if key == NOTIFY_TIMEOUT_MS_KEY),
            "{err:?}"
        );
        let err = component(BOARD_CHANNEL_ROW)
            .unwrap()
            .validate(&shipped())
            .unwrap_err();
        assert!(matches!(err, ConfigError::MissingKey(_)), "{err:?}");
    }

    #[test]
    fn merge_overlays_and_null_removes() {
        let merged = merge_row(
            NOTIFY_ROW,
            Some(&json!({"enabled": true, "url": "a"})),
            &json!({"url": "b", "enabled": null, "kind": "ntfy"}),
        )
        .unwrap();
        assert_eq!(merged, json!({"url": "b", "kind": "ntfy"}));
        assert!(merge_row(NOTIFY_ROW, None, &json!([1])).is_err());
    }

    #[test]
    fn canonical_keeps_only_the_set_fields() {
        let c = component(NOTIFY_ROW)
            .unwrap()
            .canonical(&json!({"timeout_ms": 5}))
            .unwrap();
        assert_eq!(c, json!({"timeout_ms": 5}));
    }

    #[test]
    fn a_pdf_gate_row_overrides_one_cap_and_names_itself() {
        let c = over_every_shipped(&[(PDF_GATE_ROW, json!({"max_pages": 3}))]);
        let caps = resolve_pdf_gate_caps(&c).unwrap();
        assert_eq!(caps.max_pages.value, 3);
        assert_eq!(
            caps.max_pages.provenance,
            Provenance::Settings(PDF_GATE_ROW.into())
        );
        assert_eq!(caps.max_file_bytes.provenance, Provenance::Default);
    }

    #[test]
    fn a_zero_pdf_gate_row_is_refused_by_the_resolver() {
        let c = over_every_shipped(&[(PDF_GATE_ROW, json!({"max_pages": 0}))]);
        let err = component(PDF_GATE_ROW).unwrap().validate(&c).unwrap_err();
        assert!(
            matches!(&err, ConfigError::InvalidCap { key, value: 0 } if key == "doc.pdf_gate.max_pages"),
            "{err:?}"
        );
        let err = component_layer([(PDF_GATE_ROW.to_owned(), json!({"max_page": 3}))]).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidSettingsRow { .. }),
            "{err:?}"
        );
    }

    #[test]
    fn an_ingest_wait_row_overrides_the_shipped_wait_and_names_itself() {
        let c = over_every_shipped(&[(INGEST_WAIT_ROW, json!({"timeout_ms": 2000}))]);
        let got = resolve_ingest_wait(&c).unwrap();
        assert_eq!(got.value.get(), 2000);
        assert_eq!(got.provenance, Provenance::Settings(INGEST_WAIT_ROW.into()));
        let err = component(INGEST_WAIT_ROW)
            .unwrap()
            .validate(&over_every_shipped(&[(
                INGEST_WAIT_ROW,
                json!({"timeout_ms": 0}),
            )]))
            .unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidCap { value: 0, .. }),
            "{err:?}"
        );
    }

    /// The per-model analogy of a weights row: a sparse row moves one value,
    /// keeps the shipped rest, and an out-of-domain value is the resolver's
    /// refusal by key.
    #[test]
    fn a_weights_row_overrides_one_weight_and_the_resolver_refuses_its_domain() {
        let c = over_every_shipped(&[(WEIGHTS_ROW, json!({"activation_weight": 0.25}))]);
        let w = crate::resolve_weights_config(&c).unwrap();
        assert_eq!(w.activation_weight.value.get(), 0.25);
        assert_eq!(
            w.activation_weight.provenance,
            Provenance::Settings(WEIGHTS_ROW.into())
        );
        assert_eq!(w.veracity_weight.provenance, Provenance::Default);
        let err = component(WEIGHTS_ROW)
            .unwrap()
            .validate(&over_every_shipped(&[(
                WEIGHTS_ROW,
                json!({"decay_floor": 2.0}),
            )]))
            .unwrap_err();
        assert!(
            matches!(&err, ConfigError::WeightOutOfDomain { key, .. } if key == "weights.decay_floor"),
            "{err:?}"
        );
    }

    /// An integer typed into a real-valued weight is accepted as that number.
    #[test]
    fn an_integer_weight_reads_as_its_real_value() {
        let c = over_every_shipped(&[(WEIGHTS_ROW, json!({"ucb_c": 2}))]);
        assert_eq!(
            crate::resolve_weights_config(&c).unwrap().ucb_c.value.get(),
            2.0
        );
    }

    #[test]
    fn a_zero_batch_bound_is_refused_by_key() {
        for field in EmbedBatchRow::FIELDS {
            let err = component(EMBED_BATCH_ROW)
                .unwrap()
                .validate(&over_every_shipped(&[(EMBED_BATCH_ROW, {
                    let mut row = serde_json::Map::new();
                    row.insert((*field).to_owned(), json!(0));
                    Json::Object(row)
                })]))
                .unwrap_err();
            let want = format!("{EMBED_BATCH_ROW}.{field}");
            assert!(
                matches!(&err, ConfigError::InvalidCap { key, value: 0 } if *key == want),
                "{field}: {err:?}"
            );
        }
    }

    #[test]
    fn board_write_embedding_bounds_are_editable_and_refuse_zero() {
        let key = "board.write_embeddings";
        let component = component(key).expect("board write bounds must be editable");
        let cascade = over_every_shipped(&[(key, json!({"concurrency": 2, "timeout_ms": 750}))]);
        component.validate(&cascade).expect("positive bounds");
        let concurrency: crate::Resolved<std::num::NonZeroUsize> = cascade
            .resolve("board.write_embeddings.concurrency")
            .expect("bound");
        assert_eq!(concurrency.value.get(), 2);
        assert_eq!(concurrency.provenance, Provenance::Settings(key.into()));
        for field in [
            "concurrency",
            "timeout_ms",
            "batch_items",
            "retry_interval_ms",
        ] {
            let row = Json::Object([(field.to_owned(), json!(0))].into_iter().collect());
            assert!(
                component
                    .validate(&over_every_shipped(&[(key, row)]))
                    .is_err(),
                "{field}"
            );
        }
    }

    #[test]
    fn workflow_storage_split_and_work_rows_reach_their_resolvers() {
        let c = over_every_shipped(&[
            (WORKFLOW_RUN_ROW, json!({"spawn_concurrency": 2})),
            (STORAGE_WRITE_ROW, json!({"max_attempts": 3})),
            (SPLIT_ROW, json!({"max_chars": 900})),
            (WORK_LIMITS_ROW, json!({"title_max_chars": 80})),
        ]);
        assert_eq!(
            crate::resolve_workflow_run_bounds(&c)
                .unwrap()
                .spawn_concurrency
                .provenance,
            Provenance::Settings(WORKFLOW_RUN_ROW.into())
        );
        assert_eq!(
            crate::resolve_storage_write_contention(&c)
                .unwrap()
                .max_attempts
                .value,
            3
        );
        let split = crate::resolve_split_max_chars(&c).unwrap();
        assert_eq!(
            (split.value.get(), split.provenance),
            (900, Provenance::Settings(SPLIT_ROW.into()))
        );
        assert_eq!(
            crate::resolve_work_limits(&c)
                .unwrap()
                .title_max_chars
                .value
                .get(),
            80
        );
        for (key, bad) in [
            (WORKFLOW_RUN_ROW, json!({"spawn_concurrency": 0})),
            (SPLIT_ROW, json!({"max_chars": 0})),
            (WORK_LIMITS_ROW, json!({"body_max_chars": 0})),
        ] {
            assert!(
                component(key)
                    .unwrap()
                    .validate(&over_every_shipped(&[(key, bad.clone())]))
                    .is_err(),
                "{key} {bad}"
            );
        }
    }

    #[test]
    fn a_vector_search_row_declares_approximate_and_a_partial_one_is_refused() {
        let full = json!({"mode": "approximate", "candidates": 64, "search_l": 32,
            "insert_l": 64, "max_neighbors": 16, "alpha": 1.2, "compress_neighbors": "float8"});
        let c = over_every_shipped(&[(VECTOR_SEARCH_ROW, full)]);
        let declared = crate::resolve_vector_search(&c).unwrap();
        assert!(matches!(
            declared.mode,
            crate::VectorSearchDeclaration::Approximate { .. }
        ));
        assert_eq!(
            declared.declared_by,
            Some(Provenance::Settings(VECTOR_SEARCH_ROW.into()))
        );
        let err = component(VECTOR_SEARCH_ROW)
            .unwrap()
            .validate(&over_every_shipped(&[(
                VECTOR_SEARCH_ROW,
                json!({"candidates": 64}),
            )]))
            .unwrap_err();
        assert!(
            matches!(
                err,
                ConfigError::VectorSearchParameterWithoutApproximate { .. }
            ),
            "{err:?}"
        );
    }

    #[test]
    fn gdd_doc_and_storage_rows_refuse_a_blank_path_and_a_half_identity() {
        for (key, bad, want) in [
            (GDD_ROW, json!({"wal_dir": " "}), GDD_WAL_DIR_KEY),
            (DOC_ROW, json!({"pdfium_lib_path": ""}), PDFIUM_LIB_PATH_KEY),
            (STORAGE_ROW, json!({"db_path": "  "}), DB_PATH_KEY),
        ] {
            let err = component(key)
                .unwrap()
                .validate(&over_every_shipped(&[(key, bad)]))
                .unwrap_err();
            assert!(
                matches!(&err, ConfigError::EmptyPathValue { key } if key == want),
                "{err:?}"
            );
        }
        let err = component(GDD_ROW)
            .unwrap()
            .validate(&over_every_shipped(&[(
                GDD_ROW,
                json!({"commit_name": "Ada"}),
            )]))
            .unwrap_err();
        assert!(
            matches!(err, ConfigError::PartialGitIdentity { .. }),
            "{err:?}"
        );
        let c = over_every_shipped(&[
            (
                GDD_ROW,
                json!({"commit_name": "Ada", "commit_email": "ada@example.invalid"}),
            ),
            (STORAGE_ROW, json!({"db_path": ":memory:"})),
        ]);
        let id = crate::resolve_git_identity(&c).unwrap().expect("declared");
        assert_eq!(id.name.provenance, Provenance::Settings(GDD_ROW.into()));
        assert_eq!(
            c.resolve::<String>(DB_PATH_KEY).unwrap().provenance,
            Provenance::Settings(STORAGE_ROW.into())
        );
    }

    #[test]
    fn every_component_is_host_owned_and_childless_with_unique_keys() {
        let mut seen = std::collections::BTreeSet::new();
        for c in COMPONENTS {
            assert_eq!(c.owner, ComponentOwner::Host);
            assert!(c.children.is_empty());
            assert!(seen.insert(c.key), "{} registered twice", c.key);
        }
    }

    /// A number a signed integer cannot hold is refused by name, never wrapped.
    #[test]
    fn an_unsigned_number_past_i64_is_refused() {
        let err = to_toml("x", json!(u64::MAX)).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidSettingsRow { .. }),
            "{err:?}"
        );
    }
}
