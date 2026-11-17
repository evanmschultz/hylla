//! Typed errors for `audit.db` operations.
//!
//! `thiserror`-derived, library-grade (no `anyhow`): callers branch on the
//! variant, never string-match. Driver failures wrap their source; domain
//! failures carry the context needed to act.

use std::fmt;

use thiserror::Error;

/// Everything an `audit.db` call can fail with.
#[derive(Debug, Error)]
pub enum AuditError {
    /// The opened database's `PRAGMA user_version` is newer than this build
    /// knows how to read. Refusing loudly (rather than reading a v(N+1) file
    /// through v(N) code) prevents silent misinterpretation of columns a
    /// future migration added or reshaped.
    #[error("audit.db schema version {found} is newer than supported version {supported}")]
    UnsupportedSchemaVersion {
        /// The `user_version` actually found in the file.
        found: i64,
        /// The highest version this build's migrations produce.
        supported: i64,
    },

    /// `PRAGMA journal_mode=WAL` answered another mode, so each commit would
    /// cost a rollback journal's several syncs.
    #[error("PRAGMA journal_mode=WAL answered {observed:?}; audit.db cannot write ahead")]
    NotWriteAhead {
        /// The mode SQLite answered.
        observed: String,
    },

    /// [`crate::AuditDb::promote`] was handed a run whose `run_id` is empty.
    /// The `run_id` is the caller-supplied UUIDv7 primary key that every
    /// tool-call and contribution row references; an empty key would collapse
    /// distinct runs onto one PK. Rejected fail-loud before any write.
    #[error("run_id must be non-empty (caller supplies the UUIDv7 primary key)")]
    EmptyRunId,

    /// An [`crate::AdmissionRecord`]'s `workflow_run_id` arrived padded with
    /// whitespace. The id is composed into a work-card key, and the work graph
    /// refuses a padded name MID-RUN, naming a key nobody wrote; refused here it
    /// names the id as the caller gave it. `" r "` and `"r"` would also be two
    /// runs.
    #[error("workflow_run_id {run_id:?} has leading or trailing whitespace")]
    PaddedRunId {
        /// The refused id, as given.
        run_id: String,
    },

    /// A workflow run already has an audit report. A run is audited once; the
    /// stored report is left untouched.
    #[error("workflow run {workflow_run_id} already has an audit report")]
    WorkflowAuditExists {
        /// The run that was already audited.
        workflow_run_id: String,
    },

    /// A live run start reused an identity already present in `runs`.
    #[error("live audit run {run_id} already exists")]
    RunAlreadyExists {
        /// The colliding run identity.
        run_id: String,
    },

    /// A lifecycle transition targeted a run absent from `runs`.
    #[error("live audit run {run_id} does not exist")]
    RunNotFound {
        /// The missing run identity.
        run_id: String,
    },

    /// A call start or run finish targeted a row that is not canonically running.
    #[error("live audit run {run_id} is not running")]
    RunNotRunning {
        /// The terminal or malformed run identity.
        run_id: String,
    },

    /// Run finalization was attempted while request intents still lacked results.
    #[error("live audit run {run_id} has {count} pending tool call(s)")]
    PendingToolCalls {
        /// The run that cannot yet finish.
        run_id: String,
        /// Exact number of canonical pending rows.
        count: u64,
    },

    /// A call finalization targeted an absent `(run_id, seq)` row.
    #[error("live audit tool call ({run_id}, {seq}) does not exist")]
    ToolCallNotFound {
        /// Owning run identity.
        run_id: String,
        /// Per-run call sequence.
        seq: i64,
    },

    /// A call finalization targeted a row no longer canonically pending.
    #[error("live audit tool call ({run_id}, {seq}) is not pending")]
    ToolCallNotPending {
        /// Owning run identity.
        run_id: String,
        /// Per-run call sequence.
        seq: i64,
    },

    /// `MAX(seq) + 1` cannot be represented by the schema's signed integer.
    #[error("live audit tool-call sequence exhausted for run {run_id}")]
    SequenceExhausted {
        /// Run whose sequence reached `i64::MAX`.
        run_id: String,
    },

    /// Caller-supplied run terminal values violate the live lifecycle contract.
    #[error("invalid live audit completion for run {run_id}: {reason}")]
    InvalidRunCompletion {
        /// Run being finalized.
        run_id: String,
        /// Stable, actionable contract violation.
        reason: String,
    },

    /// Caller-supplied call result metadata violates the lifecycle contract.
    #[error("invalid live audit completion for tool call ({run_id}, {seq}): {reason}")]
    InvalidToolCallCompletion {
        /// Owning run identity.
        run_id: String,
        /// Per-run call sequence.
        seq: i64,
        /// Stable, actionable contract violation.
        reason: String,
    },

    /// Completed-transcript promotion attempted to use a reserved live sentinel.
    #[error("promotion for run {run_id} contains pending lifecycle state at seq {seq:?}")]
    PromoteContainsPendingState {
        /// Promoted run identity.
        run_id: String,
        /// `None` for the run sentinel; `Some(seq)` for a pending call sentinel.
        seq: Option<i64>,
    },

    /// A row read back from storage could not be reconstructed into a valid
    /// domain value (unknown column shape, out-of-range integer). This crate is
    /// the sole writer of every column, so this signals real corruption —
    /// surfaced loudly, never coerced to a default. The run the row belongs to is a typed field,
    /// so a caller that already names the run can say what is wrong without naming it twice.
    #[error(
        "stored audit row failed to reconstruct a valid value: {}",
        corrupt_row(.run_id.as_deref(), .detail)
    )]
    CorruptRow {
        /// The run whose row is malformed, when the row is a run's own.
        run_id: Option<String>,
        /// What is wrong with the row, in words that follow the run's id.
        detail: String,
    },

    /// A time handed to the store has no stored form: every audit time is
    /// stored as RFC 3339 UTC with milliseconds, which holds the years 0000
    /// to 9999 only. Nothing was written.
    #[error(transparent)]
    Time(#[from] hylla_sqlite::utc::TimeError),

    /// [`crate::AuditDb::promote_if_absent`] found the `run_id` already durable
    /// but with a DIFFERENT `transcript_xxh64` — the retry is not the same run (a
    /// `run_id` collision or a divergent promotion marker). Surfaced fail-loud
    /// instead of reporting the stored run's counts as though the caller's own
    /// (different) data had landed. A same-payload retry stays a silent no-op.
    #[error(
        "promote_if_absent divergence for run {run_id}: stored transcript_xxh64 {stored} != incoming {incoming}"
    )]
    PromoteDivergence {
        /// The colliding `run_id`.
        run_id: String,
        /// The `transcript_xxh64` already durable for that `run_id`.
        stored: String,
        /// The `transcript_xxh64` the retry tried to promote.
        incoming: String,
    },

    /// A [`crate::Contribution`]'s `pct` fell outside the closed fraction range
    /// `[0.0, 1.0]`. audit.db stores contribution weight as a FRACTION, never a
    /// percent — a percent-scaled value (e.g. fusion's `0..100`) inserted verbatim
    /// would be a silent 100x unit error. Rejected fail-loud BEFORE any write,
    /// never clamped or stored. NaN / infinite `pct` land here too
    /// (`RangeInclusive::contains` is `false` for NaN), so no bad value reaches
    /// the storage-layer CHECK — that CHECK guards only finite raw-INSERT bypass.
    #[error(
        "contribution pct {pct} for agent {agent_id} outside fraction range [0.0, 1.0] \
         (audit.db stores a FRACTION, never a percent)"
    )]
    PctOutOfRange {
        /// The contributing agent whose `pct` was out of range.
        agent_id: String,
        /// The rejected `pct` value.
        pct: f64,
    },

    /// An [`crate::AdmissionRecord`] scope column arrived blank. The schema's
    /// `NOT NULL` cannot see an empty string, and a capability scoped to `""`
    /// pins nothing. Refused before any write, never stored and never defaulted
    /// (a `'main'` default would invent a scope nobody granted). What admit
    /// compares and on which arm: crates/hylla-runtime/src/admission.rs,
    /// `admit`'s docstring.
    #[error("admission scope column {column} must be non-empty (an empty scope pins nothing)")]
    EmptyAdmissionScope {
        /// Which scope column was blank.
        column: String,
    },

    /// A [`crate::WorkflowAudit`] names a blank workflow definition, so the report
    /// could never be found by the definition it audits. Refused before any write.
    #[error("a workflow audit report must name its workflow definition")]
    EmptyWorkflowId,

    /// A model call named a blank value where one is required: its `call_id`,
    /// `label`, `provider`, `model`, `endpoint` or a digest, or an identity
    /// given as `Some` but blank. Refused before any write.
    #[error("model call {call_id:?}: {field} must be non-blank")]
    BlankModelCallField {
        /// The call, as given (may itself be the blank value).
        call_id: String,
        /// Which field was blank.
        field: String,
    },

    /// A model call's values break the record's contract: a negative count, an
    /// end before the start, a cost that is not a finite non-negative number, a
    /// finish that names no outcome, or a response body without its digest.
    /// Refused before any write.
    #[error("invalid model call {call_id}: {reason}")]
    InvalidModelCall {
        /// The call being written.
        call_id: String,
        /// Stable, actionable contract violation.
        reason: String,
    },

    /// A finish named a call that was never begun.
    #[error("model call {call_id} was never begun")]
    ModelCallNotFound {
        /// The missing call.
        call_id: String,
    },

    /// A replayed begin or finish carried content that differs from what is
    /// stored under the same `call_id`. The stored row is left untouched.
    #[error("model call {call_id}: the replayed {step} differs from the stored one in {fields:?}")]
    ModelCallDivergence {
        /// The colliding call.
        call_id: String,
        /// `begin` or `finish`.
        step: &'static str,
        /// Every field whose stored value differs from the replay. Boxed so
        /// the error stays small for every caller that returns it.
        fields: Box<[String]>,
    },

    /// A model-call retention policy that cannot be applied: a window under
    /// one millisecond, or a delete window not longer than the compact window.
    /// Refused before any write; no `gc_log` row is written.
    #[error("invalid model call retention: {reason}")]
    InvalidModelCallRetention {
        /// Stable, actionable contract violation.
        reason: String,
    },

    /// An underlying storage-driver failure (SQL, IO, or a constraint violation
    /// — e.g. a duplicate `run_id` PK on a re-`promote`, or a `pct` CHECK
    /// violation surfaced by the storage-layer defense-in-depth). Callers cannot
    /// branch on it by variant; the payload is [`BackendError`], opaque so the
    /// driver never becomes part of a consumer's own contract.
    #[error("audit.db backend error: {0}")]
    Backend(#[from] BackendError),

    /// Another connection held `audit.db`'s lock through every attempt of the
    /// DECLARED `storage.write.*` policy. Nothing of the refused operation is
    /// stored; a later call, once the rival is done, can succeed.
    #[error(
        "audit.db at {database} stayed locked by another connection (SQLite code {primary_code}) \
         through the declared storage.write policy: {attempts} attempts"
    )]
    LockContended {
        /// The file the lock was on.
        database: String,
        /// Attempts made: the declared `max_attempts`.
        attempts: u32,
        /// Masked primary result code of the last refusal: 5 or 6.
        primary_code: i32,
    },
}

/// [`AuditError::CorruptRow`]'s words: the run, when there is one, then what is wrong.
fn corrupt_row(run_id: Option<&str>, detail: &str) -> String {
    match run_id {
        Some(run_id) => format!("run {run_id} {detail}"),
        None => detail.to_owned(),
    }
}

impl AuditError {
    /// A malformed row that belongs to no one run.
    pub(crate) fn corrupt(detail: impl Into<String>) -> Self {
        Self::CorruptRow {
            run_id: None,
            detail: detail.into(),
        }
    }

    /// A malformed row of run `run_id`; `detail` reads after the run's id.
    pub(crate) fn corrupt_run(run_id: &str, detail: impl Into<String>) -> Self {
        Self::CorruptRow {
            run_id: Some(run_id.to_owned()),
            detail: detail.into(),
        }
    }
}

/// The storage driver's own failure, sealed.
///
/// Naming the driver's error type in a public variant would put it in the
/// contract of every crate that matches on [`AuditError`] — the engine would
/// then be unswappable without a rewrite, not a swap. Mirrors
/// `hylla_storage::StorageError::Backend`, which the corpus port already seals
/// this way. The cause stays reachable through
/// [`std::error::Error::source`], so a failure is no harder to diagnose.
#[derive(Debug)]
pub struct BackendError(hylla_sqlite::Fault);

impl BackendError {
    pub(crate) fn new(source: impl Into<hylla_sqlite::Fault>) -> Self {
        Self(source.into())
    }

    /// The primary busy/locked code (5 or 6) when a rival's lock refused the
    /// call, `None` for any other failure.
    pub(crate) fn lock_code(&self) -> Option<i32> {
        match &self.0 {
            hylla_sqlite::Fault::Driver(source) => hylla_sqlite::contention::lock_code(source),
            _ => None,
        }
    }

    /// SQLite's own `(primary, extended)` result code, when the failure
    /// carries one. Tests read it so a refusal is pinned to the constraint
    /// that caused it without naming the driver's error type.
    #[cfg(test)]
    pub(crate) fn code(&self) -> Option<(i32, i32)> {
        match &self.0 {
            // A statement SQLite refuses to compile arrives as its own driver
            // variant, which the driver's code accessors skip.
            hylla_sqlite::Fault::Driver(
                rusqlite::Error::SqliteFailure(code, _)
                | rusqlite::Error::SqlInputError { error: code, .. },
            ) if code.extended_code >= 0 => Some((code.extended_code & 0xff, code.extended_code)),
            _ => None,
        }
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl std::error::Error for BackendError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

/// Seals a driver result at the `?` that would otherwise widen
/// [`AuditError`]'s contract to the driver's error type.
///
/// Spelled at every site rather than left to a `From` blanket over the
/// driver's error: that blanket is itself the leak, since an impl naming the
/// driver's type is public however private the field it feeds.
pub(crate) trait SealDriverError<T> {
    fn seal(self) -> Result<T, AuditError>;
}

/// A statement run inside a turn, on the driver's own connection.
impl<T> SealDriverError<T> for Result<T, rusqlite::Error> {
    fn seal(self) -> Result<T, AuditError> {
        self.map_err(|source| AuditError::Backend(BackendError::new(source)))
    }
}

/// The seam's own refusal: the open, or a turn it could not run.
impl<T> SealDriverError<T> for Result<T, hylla_sqlite::Fault> {
    fn seal(self) -> Result<T, AuditError> {
        self.map_err(|source| AuditError::Backend(BackendError::new(source)))
    }
}

/// `?` ergonomics for this crate's OWN unit tests, which drive the driver
/// directly to build corrupt fixtures.
///
/// Gated so it cannot exist in a shipped build: an ungated impl would be public
/// API naming the driver's error type, which is the whole defect. The lib target
/// compiles without `cfg(test)`, so a production site that forgot [`seal`] still
/// fails to build.
///
/// [`seal`]: SealDriverError::seal
#[cfg(test)]
impl From<rusqlite::Error> for AuditError {
    fn from(source: rusqlite::Error) -> Self {
        Self::Backend(BackendError::new(source))
    }
}
