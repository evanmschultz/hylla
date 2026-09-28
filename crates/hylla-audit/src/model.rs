//! Typed domain values for the `audit.db` tables (SPEC section M, INV-213 — the
//! durable audit store).
//!
//! Every field maps 1:1 to a column in [`crate::migrate`]'s DDL. Timestamps are
//! caller-supplied epoch-millis `i64` (this crate never reads the clock — no
//! ambient `now()`, so callers control time and tests are deterministic). IDs
//! and JSON blobs are opaque `String`s: `run_id` is a UUIDv7 minted by the
//! caller (no id/random dep here), `*_json` columns are stored VERBATIM and
//! never parsed by this crate.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Default retention window: 30 days (OQ7 resolved). Settable per [`AuditDb::gc`]
/// call; [`Retention::default`] returns this.
///
/// [`AuditDb::gc`]: crate::AuditDb::gc
pub const DEFAULT_RETENTION_DAYS: u64 = 30;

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
    /// collapsing them makes an accident indistinguishable from a decision
    /// (`docs/MVP_DECISIONS_LOG.md` DL-304 (a)).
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
    /// column (HYLLA §1 hardcodes-nothing): a ceiling belongs to the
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
    /// contract (HYLLA §1); emptiness is refused at the write boundary.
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

/// The retention policy handed to [`AuditDb::gc`]. Default = a 30-day window
/// ([`DEFAULT_RETENTION_DAYS`]); `Forever` disables pruning entirely.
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

impl Default for Retention {
    fn default() -> Self {
        Retention::Window(Duration::from_secs(DEFAULT_RETENTION_DAYS * 24 * 60 * 60))
    }
}

/// What a [`AuditDb::gc`] pass pruned — NEVER a silent cap. The same counts are
/// also journaled to the `gc_log` table (SPEC INV-003 NO SILENT CAPS: retention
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
/// SPEC INV-003 (NO SILENT CAPS): a limit-less list drains the cursor fully and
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
