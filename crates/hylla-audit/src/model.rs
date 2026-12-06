//! Typed domain values for the `audit.db` tables, the durable audit
//! store.
//!
//! Every field maps 1:1 to a column in [`crate::migrate`]'s DDL. Timestamps are
//! caller-supplied epoch-millis `i64` (this crate never reads the clock — no
//! ambient `now()`, so callers control time and tests are deterministic). IDs
//! and JSON blobs are opaque `String`s: `run_id` is a UUIDv7 minted by the
//! caller (no id/random dep here), `*_json` columns are stored VERBATIM and
//! never parsed by this crate.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// A completed agent run's metadata — one row of the `runs` table.
///
/// The identity (`run_id`) and every timestamp are caller-supplied: promotion
/// is verbatim ingest of an already-finished run's rundir transcript, so this
/// crate mints nothing and reads no clock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunMeta {
    /// UUIDv7 primary key, minted by the caller. Non-empty (fail-loud).
    pub run_id: String,
    /// Owning workflow id, or `None` for a standalone (non-workflow) run.
    pub workflow_id: Option<String>,
    /// The isolated agent that produced this run.
    pub agent_id: String,
    /// Coarse run classifier (e.g. `enrichment`, `fusion`, `judge`, `audit`).
    pub run_kind: String,
    /// The workflow DAG step key, or `None` outside a workflow step.
    pub step_key: Option<String>,
    /// Harness that launched the agent (e.g. `claude`, `codex`, `omp`).
    pub harness: String,
    /// Model id the agent ran on.
    pub model: String,
    /// Run start, epoch millis (caller-supplied).
    pub started_ms: i64,
    /// Run end, epoch millis, or `None` if the run never recorded an end.
    pub ended_ms: Option<i64>,
    /// Terminal outcome label (e.g. `ok`, `error`, `cancelled`).
    pub outcome: String,
    /// Opaque token-usage JSON, stored verbatim (never parsed here).
    pub usage_json: String,
    /// xxHash64 (hex) of the full rundir transcript, provenance for the
    /// promoted stream.
    pub transcript_xxh64: String,
    /// The builtin-tool floor this run APPLIED — opaque JSON stored verbatim,
    /// never parsed here — or `None` for a run that recorded none.
    ///
    /// The writer records the WHOLE floor as one object: `deny`, `allow`,
    /// `args`, `settings`, `argv_allow`, `config_allow`. A bare JSON array
    /// records a DENY LIST ONLY and says nothing about the other fields.
    ///
    /// `Some` of an empty floor and `None` are DIFFERENT facts: an empty floor
    /// is a full-shell spawn, `None` is a run that recorded no floor, and
    /// collapsing them makes an accident indistinguishable from a decision.
    ///
    /// The RESOLVED declaration, never the reference alone: the referenced asset
    /// is editable, so a stored pointer would later describe a policy that never
    /// ran.
    pub applied_deny_json: Option<String>,
    /// Why a run that did not succeed stopped, in the agent's own words: its exit, its terminal
    /// result, the tail of its stderr or transcript. Bounded by the writer, which states any cut in
    /// the text. `None` for a run that succeeded or recorded nothing. The run dir is deleted after
    /// promotion, so this is the only place the reason survives.
    #[serde(default)]
    pub failure_detail: Option<String>,
    /// The WORKFLOW run that spawned this agent, distinct from `workflow_id` (the
    /// definition every run of it shares). `None` for a run no workflow run
    /// spawned, and for a row written before the column existed.
    #[serde(default)]
    pub workflow_run_id: Option<String>,
    /// Bytes of the terminal answer the agent returned; `0` when it returned
    /// none. `None` for a run that recorded no count.
    #[serde(default)]
    pub output_bytes: Option<i64>,
}

/// One tool call in a run's stream — one row of the `tool_calls` table. The
/// composite key is `(run_id, seq)`; `run_id` comes from the promoted
/// [`RunMeta`], so this record carries only its per-run `seq`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCallRecord {
    /// Monotonic per-run sequence number (0-based, caller-ordered).
    pub seq: i64,
    /// Call timestamp, epoch millis (caller-supplied).
    pub ts_ms: i64,
    /// Tool invoked (wire name).
    pub tool_name: String,
    /// Opaque call-arguments JSON, stored verbatim.
    pub args_json: String,
    /// Digest of the result payload (hash/summary), not the payload itself.
    /// Empty is valid for a promoted orphan whose transcript ended before a
    /// result event; Pending is distinguished by `result_bytes = -1`.
    pub result_digest: String,
    /// Byte length of the full result payload. `-1` is reserved exclusively for
    /// live Pending intent; terminal/promoted rows are non-negative.
    pub result_bytes: i64,
    /// `true` iff the tool call errored.
    pub is_error: bool,
}

/// Immutable identity supplied before a live MCP session begins. Terminal
/// fields are deliberately absent: [`crate::AuditDb::start_live_run`] writes the
/// canonical running sentinel and only [`LiveRunFinish`] may replace it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveRunStart {
    /// Caller-minted UUIDv7 primary key. Non-empty.
    pub run_id: String,
    /// Owning workflow id, or `None` for a standalone native session.
    pub workflow_id: Option<String>,
    /// Stable identity of the MCP client/session being audited.
    pub agent_id: String,
    /// Coarse run classifier.
    pub run_kind: String,
    /// Workflow step key, or `None` outside a workflow.
    pub step_key: Option<String>,
    /// Harness/client family.
    pub harness: String,
    /// Model id, when known to the server-side lifecycle owner.
    pub model: String,
    /// Caller-supplied start timestamp, epoch millis.
    pub started_ms: i64,
}

/// Exact terminal values replacing a live run's running sentinel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveRunFinish {
    /// Caller-supplied end timestamp, epoch millis; must not precede start.
    pub ended_ms: i64,
    /// Non-empty terminal outcome; the reserved `running` label is forbidden.
    pub outcome: String,
    /// Opaque final usage JSON, stored verbatim.
    pub usage_json: String,
    /// Non-empty xxHash64 transcript digest.
    pub transcript_xxh64: String,
}

/// Exact request bytes supplied before dispatching one live MCP tool call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveToolCallStart {
    /// Caller-supplied call timestamp, epoch millis.
    pub ts_ms: i64,
    /// Tool wire name.
    pub tool_name: String,
    /// Opaque argument JSON, stored verbatim before dispatch.
    pub args_json: String,
}

/// Exact result metadata replacing one pending call's sentinel after dispatch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveToolCallFinish {
    /// Non-empty digest of the exact result payload.
    pub result_digest: String,
    /// Non-negative byte length of the exact result payload.
    pub result_bytes: i64,
    /// `true` iff the router result is an error.
    pub is_error: bool,
}

/// Typed interpretation of one durable `runs` row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunLifecycle {
    /// Canonical live sentinel: dispatch may still append/finish calls.
    Running,
    /// Terminal row: no new calls or second finalization are legal.
    Finished,
}

/// A run row plus its validated lifecycle interpretation.
#[derive(Debug, Clone, PartialEq)]
pub struct LifecycleRun {
    /// Exact durable row.
    pub meta: RunMeta,
    /// State derived from the row's canonical sentinel/terminal shape.
    pub lifecycle: RunLifecycle,
}

/// Typed interpretation of one durable `tool_calls` row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolCallLifecycle {
    /// Exact sentinel `result_digest=""`, `result_bytes=-1`, `is_error=false`:
    /// request intent is durable but no router result was recorded.
    Pending,
    /// Terminal result metadata is durable; the historical orphan tuple
    /// `("", 0, false)` is a valid no-result terminal record.
    Finished,
}

/// A tool-call row plus its validated lifecycle interpretation.
#[derive(Debug, Clone, PartialEq)]
pub struct LifecycleToolCall {
    /// Exact durable row.
    pub record: ToolCallRecord,
    /// State derived from the row's canonical sentinel/terminal shape.
    pub lifecycle: ToolCallLifecycle,
}

/// One per-agent contribution slice — one row of the `contributions` table.
/// Records what fraction (`pct`) of a region-anchored unit an agent produced,
/// keyed by the fusion region anchor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Contribution {
    /// The workflow step this contribution belongs to, or `None`.
    pub step_key: Option<String>,
    /// xxHash64 (hex) region anchor the contribution is measured over.
    pub region_anchor_xxh64: String,
    /// The contributing agent.
    pub agent_id: String,
    /// Contribution weight as a FRACTION in the closed range `[0.0, 1.0]` (stored
    /// as SQLite `REAL`). NOT a percent: fusion measures contribution in `0..100`
    /// and MUST convert to a fraction before promote. Every out-of-range value
    /// (incl. NaN / infinite — `RangeInclusive::contains` is `false` for NaN) is
    /// rejected fail-loud at the insert API ([`crate::AuditError::PctOutOfRange`])
    /// BEFORE any SQL, so no bad `pct` ever reaches storage. The storage-layer
    /// `CHECK (pct >= 0 AND pct <= 1)` is defense-in-depth for finite values that
    /// bypass the API via a raw INSERT (a raw NaN coerces to NULL and trips
    /// `NOT NULL` instead) — never clamped, never a silent 100x error.
    pub pct: f64,
}

/// One workflow's durable spawn-lineage record — one row of
/// `workflow_admissions`. Without it a fresh
/// child PROCESS has no ancestry to recover and starts at depth 0. With it, that
/// process can look the row up by `capability_hash`.
///
/// What admit compares and on which arm: crates/hylla-runtime/src/admission.rs,
/// `admit`'s docstring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdmissionRecord {
    /// Primary key: the ADMITTED workflow run (never an agent run id).
    pub workflow_run_id: String,
    /// Lineage root; equals `workflow_run_id` for a top-level admission.
    pub root_workflow_run_id: String,
    /// Parent workflow run, `None` only at the root.
    pub parent_workflow_run_id: Option<String>,
    /// Parent AGENT audit run that reached the trigger surface — a DISTINCT
    /// domain from `parent_workflow_run_id`; `None` only at the root.
    pub parent_agent_run_id: Option<String>,
    /// Lineage depth as STORED DATA. The `i64` representation carries no bound
    /// or default, and the DDL declares neither a CHECK nor a DEFAULT for the
    /// column (nothing is hardcoded): a ceiling belongs to the
    /// per-definition DECLARATION, and `WorkflowDefinition` has no field for
    /// one. UNENFORCED AT HEAD — `hylla-runtime`'s `mint_root_admission` is the
    /// record-minting site and sets depth 0, and admit reads this field on
    /// none of its three arms. What admit compares and on which arm:
    /// crates/hylla-runtime/src/admission.rs, `admit`'s docstring. A persisted
    /// row is therefore NOT evidence a ceiling was checked. Cite an enforcement
    /// site here once its bytes exist: naming one that does not check stops the
    /// search for the check.
    pub depth: i64,
    /// JSON array of definition ids, stored VERBATIM (never parsed here); the
    /// column's `json_valid` CHECK rejects malformed text at the storage layer.
    pub definition_ancestry: String,
    /// A HASH of the bound child capability — NEVER the capability VALUE. A
    /// secret reaching disk is a breach (D2-α); this field must stay
    /// non-invertible so a lineage dump is not a credential dump.
    pub capability_hash: String,
    /// Admission wall-clock, epoch millis (caller-supplied — no ambient clock).
    pub created_ms: i64,
    /// Corpus artifact the capability was granted over. REQUIRED, never
    /// `Option`: an absent value gives admission nothing to disagree with. What
    /// admit compares and on which arm: crates/hylla-runtime/src/admission.rs,
    /// `admit`'s docstring.
    pub artifact_id: String,
    /// Branch within the artifact. Mirrors `ArtifactRef`'s mandatory-non-empty
    /// contract; emptiness is refused at the write boundary.
    pub branch: String,
    /// Snapshot the grant is pinned to. `i64` rather than text so "empty" is
    /// not representable at all.
    pub snapshot: i64,
}

/// The end-of-run audit report of one finished workflow run — one row of
/// `workflow_audits`. A workflow run is audited once, when it reaches a terminal
/// disposition; a run waiting at a gate has none yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowAudit {
    /// Primary key: the audited WORKFLOW run (never an agent run id).
    pub workflow_run_id: String,
    /// The workflow definition the run executed.
    pub workflow_id: String,
    /// When the report was written, epoch millis (caller-supplied).
    pub created_ms: i64,
    /// The report, stored verbatim and never parsed here. The column's
    /// `json_valid` CHECK refuses malformed text.
    pub report_json: String,
}

/// How one model call ended — the `model_calls.outcome` column. `Pending` is
/// the state between [`crate::AuditDb::begin_model_call`] and
/// [`crate::AuditDb::finish_model_call`]; every other arm is terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelCallOutcome {
    /// Begun, not yet finished: the request may have been sent.
    Pending,
    /// The provider answered with a success status and content.
    Ok,
    /// The provider answered with a non-success HTTP status.
    Status,
    /// No answer arrived within the caller's time limit.
    Timeout,
    /// The connection failed before an answer arrived.
    Transport,
    /// An answer arrived but could not be read.
    Decode,
    /// An answer arrived with no content.
    NoContent,
    /// The provider refused the request.
    Refused,
    /// The caller stopped the call.
    Cancelled,
}

impl ModelCallOutcome {
    /// Every outcome, in declaration order.
    pub const ALL: [Self; 9] = [
        Self::Pending,
        Self::Ok,
        Self::Status,
        Self::Timeout,
        Self::Transport,
        Self::Decode,
        Self::NoContent,
        Self::Refused,
        Self::Cancelled,
    ];

    /// The stored text.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Ok => "ok",
            Self::Status => "status",
            Self::Timeout => "timeout",
            Self::Transport => "transport",
            Self::Decode => "decode",
            Self::NoContent => "no_content",
            Self::Refused => "refused",
            Self::Cancelled => "cancelled",
        }
    }

    /// The outcome a stored text names, or `None` for text no outcome has.
    pub fn from_stored(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|outcome| outcome.as_str() == text)
    }
}

/// What is known about one model call before its request is sent, written by
/// [`crate::AuditDb::begin_model_call`].
///
/// The caller mints `call_id` (a UUIDv7) before the send and passes the exact
/// request bytes it is about to post. This crate stores the body verbatim and
/// never parses it; it computes `request_bytes` from the body itself, and takes
/// the digest from the caller (this crate carries no hash).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCallStart {
    /// Primary key, minted by the caller. Non-blank.
    pub call_id: String,
    /// Who made the call (`api` for Hylla's own calls). Non-blank.
    pub label: String,
    /// The attempt's `runs` row, or `None` for a call made outside a run.
    pub run_id: Option<String>,
    /// The workflow run the call served, or `None` outside one. Stored as text
    /// and never parsed: a resumed run's id is not a bare UUID.
    pub workflow_run_id: Option<String>,
    /// The workflow step key, or `None` outside a step.
    pub step_key: Option<String>,
    /// The item (node) the call worked on, or `None`.
    pub item_id: Option<String>,
    /// The 1-based attempt of that item, or `None`.
    pub attempt: Option<i64>,
    /// The 1-based turn within the attempt, or `None`.
    pub round: Option<i64>,
    /// The declared provider name, never its URL. Non-blank.
    pub provider: String,
    /// The model id sent. Non-blank.
    pub model: String,
    /// The endpoint path called (e.g. `chat/completions`). Non-blank.
    pub endpoint: String,
    /// When the call began, epoch millis (caller-supplied).
    pub started_ms: i64,
    /// The exact request body posted, stored verbatim.
    pub request_body: String,
    /// The caller's xxHash64 (hex) of `request_body`. Non-blank.
    pub request_xxh64: String,
}

/// What is known about one model call after it ended, written by
/// [`crate::AuditDb::finish_model_call`]. `response_body` and
/// `response_xxh64` are both present or both absent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelCallEnd {
    /// When the call ended, epoch millis (caller-supplied); not before its start.
    pub ended_ms: i64,
    /// How long the call took by the caller's own measure, in millis; non-negative.
    pub elapsed_ms: i64,
    /// How the call ended. Never [`ModelCallOutcome::Pending`].
    pub outcome: ModelCallOutcome,
    /// The HTTP status the provider answered, or `None` when none arrived.
    pub http_status: Option<u16>,
    /// Why the call failed, bounded by the writer, which states any cut.
    pub error_detail: Option<String>,
    /// Prompt tokens as reported, or `None` when not reported.
    pub prompt_tokens: Option<i64>,
    /// Completion tokens as reported, or `None` when not reported.
    pub completion_tokens: Option<i64>,
    /// Total tokens as reported, or `None` when not reported.
    pub total_tokens: Option<i64>,
    /// Reasoning tokens as reported, or `None` when not reported.
    pub reasoning_tokens: Option<i64>,
    /// The call's cost as reported, or `None` when unknown. Unknown is never
    /// stored as zero; a reported zero stays zero.
    pub cost: Option<f64>,
    /// The provider's raw usage object, stored verbatim, or `None`.
    pub usage_json: Option<String>,
    /// The exact response body received, stored verbatim, or `None` when no
    /// body arrived.
    pub response_body: Option<String>,
    /// The caller's xxHash64 (hex) of `response_body`.
    pub response_xxh64: Option<String>,
}

/// One `model_calls` row: the metadata of one model call, without its bodies.
/// What survives once the bodies are removed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelCallRecord {
    /// See [`ModelCallStart::call_id`].
    pub call_id: String,
    /// See [`ModelCallStart::label`].
    pub label: String,
    /// See [`ModelCallStart::run_id`].
    pub run_id: Option<String>,
    /// See [`ModelCallStart::workflow_run_id`].
    pub workflow_run_id: Option<String>,
    /// See [`ModelCallStart::step_key`].
    pub step_key: Option<String>,
    /// See [`ModelCallStart::item_id`].
    pub item_id: Option<String>,
    /// See [`ModelCallStart::attempt`].
    pub attempt: Option<i64>,
    /// See [`ModelCallStart::round`].
    pub round: Option<i64>,
    /// See [`ModelCallStart::provider`].
    pub provider: String,
    /// See [`ModelCallStart::model`].
    pub model: String,
    /// See [`ModelCallStart::endpoint`].
    pub endpoint: String,
    /// See [`ModelCallStart::started_ms`].
    pub started_ms: i64,
    /// See [`ModelCallEnd::ended_ms`]; `None` while pending.
    pub ended_ms: Option<i64>,
    /// See [`ModelCallEnd::elapsed_ms`]; `None` while pending.
    pub elapsed_ms: Option<i64>,
    /// See [`ModelCallEnd::outcome`].
    pub outcome: ModelCallOutcome,
    /// See [`ModelCallEnd::http_status`].
    pub http_status: Option<u16>,
    /// See [`ModelCallEnd::error_detail`].
    pub error_detail: Option<String>,
    /// See [`ModelCallEnd::prompt_tokens`].
    pub prompt_tokens: Option<i64>,
    /// See [`ModelCallEnd::completion_tokens`].
    pub completion_tokens: Option<i64>,
    /// See [`ModelCallEnd::total_tokens`].
    pub total_tokens: Option<i64>,
    /// See [`ModelCallEnd::reasoning_tokens`].
    pub reasoning_tokens: Option<i64>,
    /// See [`ModelCallEnd::cost`].
    pub cost: Option<f64>,
    /// See [`ModelCallEnd::usage_json`].
    pub usage_json: Option<String>,
    /// Byte length of the request body.
    pub request_bytes: i64,
    /// Byte length of the response body, or `None` when none arrived.
    pub response_bytes: Option<i64>,
    /// See [`ModelCallStart::request_xxh64`].
    pub request_xxh64: String,
    /// See [`ModelCallEnd::response_xxh64`].
    pub response_xxh64: Option<String>,
    /// When the bodies were removed, epoch millis, or `None` while they are kept.
    pub compacted_ms: Option<i64>,
}

/// One `model_call_bodies` row: the exact bytes a model call sent and received.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCallBodies {
    /// The call the bodies belong to.
    pub call_id: String,
    /// The exact request body posted.
    pub request_body: String,
    /// The exact response body received, or `None` while pending or when no
    /// body arrived.
    pub response_body: Option<String>,
}

/// Whether a model-call write stored new data or met the same data already
/// stored. A replay with the same id and the same content joins; a replay with
/// changed content is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelCallWrite {
    /// The write stored the data.
    Written,
    /// The same data was already stored; nothing changed.
    Joined,
}

/// Outcome of a lineage lookup keyed by `capability_hash`
/// ([`AuditDb::admission_by_capability_hash`]). Three arms because the column
/// carries no `UNIQUE` constraint and no index, so MANY is representable on
/// disk: collapsing it to `Option` would hand a caller an arbitrary row as
/// though it were THE capability's lineage.
///
/// [`AuditDb::admission_by_capability_hash`]: crate::AuditDb::admission_by_capability_hash
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdmissionLineage {
    /// No admission bound that hash.
    Absent,
    /// Exactly one admission bound that hash.
    Unique(AdmissionRecord),
    /// Two or more admissions share the hash — a refusal, never a result.
    Ambiguous {
        /// Every colliding `workflow_run_id`, ascending: the caller needs the
        /// identities to say which lineage it meant.
        workflow_run_ids: Vec<String>,
    },
}

/// The retention policy handed to [`AuditDb::gc`]. It has no default: the
/// caller passes the window its declaration names; `Forever` disables pruning
/// entirely.
///
/// [`AuditDb::gc`]: crate::AuditDb::gc
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Retention {
    /// Prune runs whose age (`now_ms - COALESCE(ended_ms, started_ms)`) exceeds
    /// this window, with their tool calls and contributions.
    Window(Duration),
    /// Keep everything; [`AuditDb::gc`] prunes nothing (but still journals a
    /// zero-count gc event, so "we ran gc and kept all" is auditable).
    ///
    /// [`AuditDb::gc`]: crate::AuditDb::gc
    Forever,
}

/// What a [`AuditDb::gc`] pass pruned — NEVER a silent cap. The same counts are
/// also journaled to the `gc_log` table (NO SILENT CAPS: retention
/// reports what it removed).
///
/// [`AuditDb::gc`]: crate::AuditDb::gc
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GcReport {
    /// Number of `runs` rows deleted.
    pub pruned_runs: u64,
    /// Number of `tool_calls` rows deleted (across all pruned runs).
    pub pruned_calls: u64,
    /// Number of `workflow_audits` rows deleted: reports written before the
    /// cutoff.
    pub pruned_workflow_audits: u64,
}

/// One retention pass as `gc_log` journals it: a pass of [`AuditDb::gc`] or of
/// [`AuditDb::gc_model_calls`], whose counters the other kind leaves at zero.
///
/// [`AuditDb::gc`]: crate::AuditDb::gc
/// [`AuditDb::gc_model_calls`]: crate::AuditDb::gc_model_calls
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GcPass {
    /// The `now_ms` the pass was given, epoch millis.
    pub at_ms: i64,
    /// The retention the pass applied, as journalled: `window_ms:<n>`,
    /// `forever`, or a model-call label.
    pub retention: String,
    /// `runs` rows deleted.
    pub pruned_runs: u64,
    /// `tool_calls` rows deleted.
    pub pruned_calls: u64,
    /// `workflow_audits` rows deleted.
    pub pruned_workflow_audits: u64,
    /// Model calls whose bodies were removed.
    pub compacted_model_calls: u64,
    /// Model calls removed whole.
    pub pruned_model_calls: u64,
}

/// The retention policy handed to [`AuditDb::gc_model_calls`]. Each window is
/// measured back from the caller's `now_ms` to a call's start, at millisecond
/// precision: a call started exactly one window ago is kept.
///
/// Compaction always has a window. Deletion may have none, which keeps every
/// call's metadata for ever. A window under one millisecond, or a delete window
/// not longer than the compact window, is refused.
///
/// [`AuditDb::gc_model_calls`]: crate::AuditDb::gc_model_calls
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelCallRetention {
    /// Remove a call's bodies once it started longer ago than this. The
    /// metadata row stays and is marked compacted.
    pub compact_after: Duration,
    /// Remove a call whole, metadata and bodies, once it started longer ago
    /// than this; `None` never removes a call.
    pub delete_after: Option<Duration>,
}

/// What a [`AuditDb::gc_model_calls`] pass removed. The same counts are
/// journaled to `gc_log` in the same transaction.
///
/// [`AuditDb::gc_model_calls`]: crate::AuditDb::gc_model_calls
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelCallGcReport {
    /// Calls whose bodies this pass removed; their metadata rows stay.
    pub compacted_model_calls: u64,
    /// Calls this pass removed whole, metadata and any bodies.
    pub pruned_model_calls: u64,
}

/// What [`AuditDb::model_call_bodies`] found for one call.
///
/// [`AuditDb::model_call_bodies`]: crate::AuditDb::model_call_bodies
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelCallBodiesRead {
    /// The bodies are stored.
    Stored(ModelCallBodies),
    /// A retention pass removed the bodies; the call's metadata row remains.
    Compacted {
        /// When the bodies were removed, epoch millis.
        compacted_ms: i64,
    },
    /// No call with this id is stored: it was never begun, or a retention
    /// pass removed it whole.
    NotFound,
}

/// What a [`AuditDb::promote`] wrote — every count equals the input length by
/// construction (each record is one INSERT in the same transaction), so a
/// caller can assert verbatim ingest without a follow-up query.
///
/// [`AuditDb::promote`]: crate::AuditDb::promote
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromoteReport {
    /// Tool-call rows written (== input slice length).
    pub tool_calls_written: usize,
    /// Contribution rows written (== input slice length).
    pub contributions_written: usize,
}

/// The result of a list read: the rows plus whether an explicit `limit`
/// truncated the full set.
///
/// NO SILENT CAPS: a limit-less list drains the cursor fully and
/// reports `truncated = false`; the `LIMIT` clause `list_drained` appends is the
/// one truncation source, and it sets `truncated = true` off the `limit + 1`
/// probe row so the caller learns more rows exist.
#[derive(Debug, Clone, PartialEq)]
pub struct Listing<T> {
    /// The rows returned, in `ORDER BY` order, honoring any `limit`.
    pub items: Vec<T>,
    /// `true` iff an explicit `limit` cut off rows that otherwise exist.
    /// Always `false` for a limit-less (fully drained) read.
    pub truncated: bool,
}
