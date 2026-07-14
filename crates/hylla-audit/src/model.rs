//! Typed domain values for the `audit.db` tables (SPEC §14.5).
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
    pub result_digest: String,
    /// Byte length of the full result payload (for size accounting).
    pub result_bytes: i64,
    /// `true` iff the tool call errored.
    pub is_error: bool,
}

/// One per-agent contribution slice — one row of the `contributions` table.
/// Records what fraction (`pct`) of a region-anchored unit an agent produced,
/// keyed by the fusion region anchor (SPEC: per-agent contribution %).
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
/// also journaled to the `gc_log` table (SPEC §1.1.22 NO SILENT CAPS: retention
/// reports exactly what it removed).
///
/// [`AuditDb::gc`]: crate::AuditDb::gc
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GcReport {
    /// Number of `runs` rows deleted.
    pub pruned_runs: u64,
    /// Number of `tool_calls` rows deleted (across all pruned runs).
    pub pruned_calls: u64,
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
/// SPEC §1.1.22 (NO SILENT CAPS): a default (limit-less) list drains the cursor
/// fully and always reports `truncated = false`; an explicit `limit` is the
/// ONLY thing that may truncate, and when it does `truncated = true` tells the
/// caller more rows exist. The flag is never silently swallowed.
#[derive(Debug, Clone, PartialEq)]
pub struct Listing<T> {
    /// The rows returned, in `ORDER BY` order, honoring any `limit`.
    pub items: Vec<T>,
    /// `true` iff an explicit `limit` cut off rows that otherwise exist.
    /// Always `false` for a limit-less (fully drained) read.
    pub truncated: bool,
}
