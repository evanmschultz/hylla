//! Declared workflow event vocabulary + envelope + persist-then-broadcast
//! emitter (the agent-honesty surface).
//!
//! Event names are an OPEN registry: a name exists because a row in
//! `settings.db`'s `workflow_event_names` declares it, with its scope and the
//! kanban column it moves a step to. The emitter resolves every name against
//! that declaration and REFUSES an undeclared one loudly
//! ([`EventError::UnknownName`]), which also refuses what no compiled list
//! anticipated. The names Hylla itself emits ship as seeded default rows;
//! [`EventName::SEEDED`] holds matching handles, and the declaration — not the
//! handle — is what an emit honours.
//! Every event travels in one [`Event`] envelope keyed by a monotonic UUIDv7
//! [`EventId`] that doubles as the subscription cursor.
//!
//! ## Why a hand-rolled UUIDv7 (no `uuid` crate)
//! The `uuid` crate is not a dependency here and its `v7` feature is not enabled
//! workspace-wide. More fundamentally, a *spec* UUIDv7 fills its sub-millisecond
//! bits with RANDOM data, which does NOT guarantee strict ordering between two
//! ids minted in the same millisecond — but W4 AC5 requires event ids strictly
//! ordered *within a run*. So [`EventIdGen`] mints monotonic UUIDv7-shaped ids:
//! a 48-bit Unix-ms timestamp prefix (version nibble `0x7`, variant bits `0b10`)
//! with a per-generator monotonic counter packed MSB-first into the remaining
//! bits. One generator per emitter ⇒ ids strictly increase (lexicographically
//! == chronologically), even across a stalled or backwards clock.
//!
//! ## Persist-then-broadcast
//! [`EventEmitter::emit`] appends the event to `settings.db` (durable) BEFORE it
//! is sent on the in-process broadcast channel: a subscriber can never observe
//! an event that is not yet replayable from the log (AC1).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use hylla_settings::{EventNameDecl, EventRow, SettingsDb, SettingsError};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value as Json;
use thiserror::Error;
use tokio::sync::{Mutex, broadcast};

use crate::board::Column;

/// A workflow event name AS DECLARED: its wire string plus the declaration's
/// scope and board column.
///
/// Carrying the declaration keeps [`crate::Board::fold`] pure — the fold reads
/// the column off the event instead of consulting a registry. Values come only
/// from a declaration row or from a [`Self::SEEDED`] handle, so an unresolved
/// name is unrepresentable; [`EventEmitter::emit`] re-resolves even a seeded
/// handle, so a redeclared or retired seed row wins over the handle.
///
/// Equality is by wire string: two resolutions of one name compare equal even
/// after its declaration changed. Serializes as the bare wire string.
#[derive(Debug, Clone)]
pub struct EventName {
    wire: Cow<'static, str>,
    scope: EventScope,
    column: Option<Column>,
}

impl PartialEq for EventName {
    fn eq(&self, other: &Self) -> bool {
        self.wire == other.wire
    }
}

impl Eq for EventName {}

impl Serialize for EventName {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.wire)
    }
}

/// Seed handles, variant-cased so call sites read as the vocabulary they name.
/// Each mirrors one seeded `workflow_event_names` row; a test locks the pairs.
#[allow(non_upper_case_globals)]
impl EventName {
    /// A workflow run began.
    pub const RunStarted: EventName = EventName::seed("run_started", EventScope::Run, None);
    /// A run terminated in failure.
    pub const RunFailed: EventName = EventName::seed("run_failed", EventScope::Run, None);
    /// A run was cancelled (operator/tree-kill).
    pub const RunCancelled: EventName = EventName::seed("run_cancelled", EventScope::Run, None);
    /// A run's workflow reached its terminal node successfully.
    pub const WorkflowCompleted: EventName =
        EventName::seed("workflow_completed", EventScope::Run, None);
    /// A step became schedulable (deps satisfied).
    pub const StepScheduled: EventName =
        EventName::seed("step_scheduled", EventScope::Step, Some(Column::Ready));
    /// A step began executing.
    pub const StepStarted: EventName =
        EventName::seed("step_started", EventScope::Step, Some(Column::Running));
    /// A step finished successfully.
    pub const StepCompleted: EventName =
        EventName::seed("step_completed", EventScope::Step, Some(Column::Done));
    /// A step failed.
    pub const StepFailed: EventName =
        EventName::seed("step_failed", EventScope::Step, Some(Column::Failed));
    /// A failed step is being retried; retry re-queues it.
    pub const StepRetrying: EventName =
        EventName::seed("step_retrying", EventScope::Step, Some(Column::Ready));
    /// A step was skipped (conditional/unreachable).
    pub const StepSkipped: EventName =
        EventName::seed("step_skipped", EventScope::Step, Some(Column::Skipped));
    /// A gate cleared; the step returns to the ready lane.
    pub const GatePassed: EventName =
        EventName::seed("gate_passed", EventScope::Gate, Some(Column::Ready));
    /// A gate blocked its step.
    pub const GateBlocked: EventName =
        EventName::seed("gate_blocked", EventScope::Gate, Some(Column::Blocked));
    /// A human-approval gate is waiting for input.
    pub const HumanGateWaiting: EventName = EventName::seed(
        "human_gate_waiting",
        EventScope::Gate,
        Some(Column::WaitingOnHuman),
    );
    /// A human-approval gate was resumed; the step runs again.
    pub const HumanGateResumed: EventName = EventName::seed(
        "human_gate_resumed",
        EventScope::Gate,
        Some(Column::Running),
    );
    /// A human gate's declared timeout lapsed with no answer; the declared
    /// expiry action runs because of it.
    pub const HumanGateExpired: EventName =
        EventName::seed("human_gate_expired", EventScope::Gate, None);
    /// QA failed the configured repeat threshold (MAST signal).
    pub const QaFailedRepeated: EventName =
        EventName::seed("qa_failed_repeated", EventScope::Verification, None);
    /// An agent's self-report diverged from its audited tool-call stream.
    pub const AuditDiscrepancy: EventName =
        EventName::seed("audit_discrepancy", EventScope::Verification, None);
    /// A fusion panel finished composing.
    pub const FusionPanelCompleted: EventName =
        EventName::seed("fusion_panel_completed", EventScope::Fusion, None);
    /// Fusion ran in a degraded mode (e.g. fell back to naive).
    pub const FusionDegraded: EventName =
        EventName::seed("fusion_degraded", EventScope::Fusion, None);
    /// Hylla spawned an isolated agent (RunDir linkage).
    pub const AgentSpawned: EventName = EventName::seed("agent_spawned", EventScope::Agent, None);
    /// A completed agent's transcript was promoted to audit.db.
    pub const AgentPromotedToAudit: EventName =
        EventName::seed("agent_promoted_to_audit", EventScope::Agent, None);
    /// A conditional began to check its predicates; a cache hit checks none
    /// and logs none. It moves no card: the `gate_passed` that follows does.
    pub const ConditionalEvaluating: EventName =
        EventName::seed("conditional_evaluating", EventScope::Gate, None);
}

impl EventName {
    /// Every seed handle, in seed-row order.
    pub const SEEDED: [EventName; 22] = [
        EventName::RunStarted,
        EventName::RunFailed,
        EventName::RunCancelled,
        EventName::WorkflowCompleted,
        EventName::StepScheduled,
        EventName::StepStarted,
        EventName::StepCompleted,
        EventName::StepFailed,
        EventName::StepRetrying,
        EventName::StepSkipped,
        EventName::GatePassed,
        EventName::GateBlocked,
        EventName::HumanGateWaiting,
        EventName::HumanGateResumed,
        EventName::QaFailedRepeated,
        EventName::AuditDiscrepancy,
        EventName::FusionPanelCompleted,
        EventName::FusionDegraded,
        EventName::AgentSpawned,
        EventName::AgentPromotedToAudit,
        EventName::HumanGateExpired,
        EventName::ConditionalEvaluating,
    ];

    const fn seed(wire: &'static str, scope: EventScope, column: Option<Column>) -> EventName {
        EventName {
            wire: Cow::Borrowed(wire),
            scope,
            column,
        }
    }

    /// Resolves a declaration row into a name.
    ///
    /// # Errors
    /// [`EventError::InvalidDeclaration`] when the row's scope is not one this
    /// build can read.
    pub fn from_decl(decl: &EventNameDecl) -> Result<EventName, EventError> {
        let scope =
            EventScope::from_wire(&decl.scope).ok_or_else(|| EventError::InvalidDeclaration {
                name: decl.name.clone(),
                reason: format!("unknown scope {:?}", decl.scope),
            })?;
        Ok(EventName {
            wire: Cow::Owned(decl.name.clone()),
            scope,
            column: decl.board_column.clone().map(Column::declared),
        })
    }

    /// The wire string.
    pub fn wire(&self) -> &str {
        &self.wire
    }

    /// The declared scope — the single source of the envelope's `scope`.
    pub fn scope(&self) -> EventScope {
        self.scope
    }

    /// The declared column a step MOVES TO when this event targets it, or
    /// `None` for an event that moves no step.
    pub fn board_column(&self) -> Option<Column> {
        self.column.clone()
    }
}

/// Coarse event scope — a cheap subscription filter axis, declared per event
/// name and carried by [`EventName::scope`] (never an independent field).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventScope {
    /// Run-lifecycle events.
    Run,
    /// Step-lifecycle events.
    Step,
    /// Gate / human-gate events.
    Gate,
    /// QA / audit-discrepancy events.
    Verification,
    /// Fusion events.
    Fusion,
    /// Agent spawn / audit-promotion events.
    Agent,
}

impl EventScope {
    /// The canonical snake_case wire string.
    pub fn wire(&self) -> &'static str {
        match self {
            EventScope::Run => "run",
            EventScope::Step => "step",
            EventScope::Gate => "gate",
            EventScope::Verification => "verification",
            EventScope::Fusion => "fusion",
            EventScope::Agent => "agent",
        }
    }

    /// Parses a declared scope string; `None` = not one this build reads.
    pub fn from_wire(s: &str) -> Option<EventScope> {
        [
            EventScope::Run,
            EventScope::Step,
            EventScope::Gate,
            EventScope::Verification,
            EventScope::Fusion,
            EventScope::Agent,
        ]
        .into_iter()
        .find(|scope| scope.wire() == s)
    }
}

/// A monotonic UUIDv7 event id — the append-only log's cursor. Lexicographic
/// string order == emission order (see [`EventIdGen`]), so `Ord` on the inner
/// string is exactly the cursor order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EventId(pub String);

impl EventId {
    /// Borrows the string form (the value stored in the log's `id` column).
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Mints monotonic UUIDv7-shaped [`EventId`]s. ONE per emitter: a `&mut`
/// counter guarantees strict ordering even within a single millisecond or
/// across a non-advancing clock (see the module docs for the bit layout).
#[derive(Debug, Default)]
pub struct EventIdGen {
    last_ms: u64,
    counter: u64,
}

impl EventIdGen {
    /// A fresh generator (counter at 0, no observed timestamp yet).
    pub fn new() -> Self {
        Self::default()
    }

    /// Mints the next id for wall-clock `now_ms`. If the clock advanced, the
    /// counter resets; otherwise (equal or backwards clock) the timestamp is
    /// pinned to the last observed value and the counter increments — so the
    /// returned id ALWAYS sorts strictly after the previous one.
    pub fn next_id(&mut self, now_ms: u64) -> EventId {
        if now_ms > self.last_ms {
            self.last_ms = now_ms;
            self.counter = 0;
        } else {
            // Clock stalled or ran backwards: keep the (non-decreasing)
            // timestamp and advance the counter so strict order still holds.
            self.counter = self.counter.wrapping_add(1);
        }
        EventId(format_uuidv7(self.last_ms, self.counter))
    }

    /// A generator whose next id sorts strictly after `stored`, whatever the
    /// clock reads: it resumes from the timestamp and counter `stored` holds.
    /// `None` when `stored` is not an id this generator's layout makes.
    pub fn seeded_after(stored: &EventId) -> Option<Self> {
        let (last_ms, counter) = parse_uuidv7(stored.as_str())?;
        Some(Self { last_ms, counter })
    }
}

/// The `(ms, counter)` pair [`format_uuidv7`] packed into `id`, or `None`
/// when `id` is not exactly the string it makes for some pair.
fn parse_uuidv7(id: &str) -> Option<(u64, u64)> {
    let hex: String = id.split('-').collect();
    if hex.len() != 32 {
        return None;
    }
    let mut b = [0u8; 16];
    for (i, byte) in b.iter_mut().enumerate() {
        *byte = u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    let ms = b[..6]
        .iter()
        .fold(0_u64, |acc, &byte| (acc << 8) | u64::from(byte));
    let rand_a = (u64::from(b[6] & 0x0F) << 8) | u64::from(b[7]);
    let rest = b[9..14]
        .iter()
        .fold(0_u64, |acc, &byte| (acc << 8) | u64::from(byte));
    let rest = (rest << 6) | u64::from(b[14] >> 2);
    let counter = (rand_a << 52) | (u64::from(b[8] & 0x3F) << 46) | rest;
    (format_uuidv7(ms, counter) == id).then_some((ms, counter))
}

/// Packs a 48-bit ms timestamp + a monotonic counter into a hyphenated UUIDv7
/// string. Version nibble `0x7` and variant bits `0b10` are constant, so they
/// do not disturb the byte-order == (timestamp, counter) ordering; the counter
/// is laid MSB-first across every non-reserved bit position.
fn format_uuidv7(ms: u64, counter: u64) -> String {
    let ts = ms & 0xFFFF_FFFF_FFFF; // low 48 bits
    let mut b = [0u8; 16];
    b[0] = (ts >> 40) as u8;
    b[1] = (ts >> 32) as u8;
    b[2] = (ts >> 24) as u8;
    b[3] = (ts >> 16) as u8;
    b[4] = (ts >> 8) as u8;
    b[5] = ts as u8;
    // rand_a (12 bits) = counter[63:52], behind the version nibble.
    let rand_a = ((counter >> 52) & 0x0FFF) as u16;
    b[6] = 0x70 | ((rand_a >> 8) & 0x0F) as u8;
    b[7] = (rand_a & 0xFF) as u8;
    // rand_b: variant 0b10 + counter[51:46] in b[8], counter[45:0] below.
    b[8] = 0x80 | ((counter >> 46) & 0x3F) as u8;
    let rest = counter & 0x3FFF_FFFF_FFFF; // low 46 bits
    b[9] = (rest >> 38) as u8;
    b[10] = (rest >> 30) as u8;
    b[11] = (rest >> 22) as u8;
    b[12] = (rest >> 14) as u8;
    b[13] = (rest >> 6) as u8;
    b[14] = ((rest << 2) & 0xFC) as u8;
    b[15] = 0;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0],
        b[1],
        b[2],
        b[3],
        b[4],
        b[5],
        b[6],
        b[7],
        b[8],
        b[9],
        b[10],
        b[11],
        b[12],
        b[13],
        b[14],
        b[15],
    )
}

/// One workflow event envelope. `scope` is the declared scope of `name`;
/// `run_id`/`workflow`/`step_key` are present only when the event targets them.
///
/// Serialize-only: an envelope is rebuilt from the log through the
/// declaration ([`EventEmitter::events_after`]), never from bare JSON, which
/// cannot say what a name was declared as.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Event {
    /// Monotonic UUIDv7 id = subscription cursor.
    pub id: EventId,
    /// Emission wall-clock (Unix milliseconds).
    pub ts_ms: u64,
    /// Coarse scope (derived from `name`).
    pub scope: EventScope,
    /// Owning run id, if any.
    pub run_id: Option<String>,
    /// Owning workflow id, if any.
    pub workflow: Option<String>,
    /// `/`-joined step instance path (see [`crate::StepKey`]), if step-targeted.
    pub step_key: Option<String>,
    /// The declared event name.
    pub name: EventName,
    /// Arbitrary per-event JSON payload.
    pub payload: Json,
    /// The logged event that caused this one, when it was caused by one.
    /// Ordering is not causality — an output-driven loop reproduces "event
    /// preceded activation" exactly — so only this recorded id answers why an
    /// activation happened. `None` for a row logged before causes were recorded.
    pub caused_by: Option<EventId>,
}

impl Event {
    /// Projects to the storage-layer [`EventRow`] (wire strings + i64 ts).
    fn to_row(&self) -> EventRow {
        EventRow {
            id: self.id.0.clone(),
            ts_ms: self.ts_ms as i64,
            scope: self.scope.wire().to_string(),
            run_id: self.run_id.clone(),
            workflow: self.workflow.clone(),
            step_key: self.step_key.clone(),
            name: self.name.wire().to_string(),
            payload: self.payload.clone(),
            caused_by: self.caused_by.as_ref().map(|c| c.0.clone()),
        }
    }

    /// Reconstructs an envelope from a stored [`EventRow`] against the
    /// declared vocabulary. `scope` comes from the declaration, so a
    /// stale/tampered scope column can never desync the typed envelope.
    ///
    /// # Errors
    /// [`EventError::UnknownName`] if the stored `name` is not declared.
    fn from_row(
        row: EventRow,
        declared: &BTreeMap<String, EventName>,
    ) -> Result<Event, EventError> {
        let name = declared
            .get(&row.name)
            .cloned()
            .ok_or_else(|| EventError::UnknownName(row.name.clone()))?;
        Ok(Event {
            id: EventId(row.id),
            ts_ms: row.ts_ms as u64,
            scope: name.scope(),
            run_id: row.run_id,
            workflow: row.workflow,
            step_key: row.step_key,
            name,
            payload: row.payload,
            caused_by: row.caused_by.map(EventId),
        })
    }
}

/// Failures emitting or reconstructing an [`Event`].
#[derive(Debug, Error)]
pub enum EventError {
    /// Persisting the event to `settings.db` failed.
    #[error("event persistence failed: {0}")]
    Persist(#[from] SettingsError),
    /// A name emitted or replayed is not declared in `workflow_event_names` —
    /// refused loud rather than coerced or dropped.
    #[error("event name {0:?} is not declared in the workflow event vocabulary")]
    UnknownName(String),
    /// A declaration row this build cannot read.
    #[error("event declaration {name:?} is invalid: {reason}")]
    InvalidDeclaration {
        /// The declared name.
        name: String,
        /// What is wrong with it.
        reason: String,
    },
    /// A declaration names a column that is not declared.
    #[error("event {event:?} names undeclared board column {column:?}")]
    UndeclaredColumn {
        /// The event being declared.
        event: String,
        /// The column it named.
        column: String,
    },
}

/// Refuses a blank or padded vocabulary key: the key IS the lookup identity,
/// so a padded declaration would be a row nobody resolves by the name they
/// wrote. Case and form are not folded — two spellings are two declarations.
fn check_key(name: &str) -> Result<(), EventError> {
    if name.is_empty() || name.trim() != name {
        return Err(EventError::InvalidDeclaration {
            name: name.to_string(),
            reason: "name must be non-empty with no surrounding whitespace".into(),
        });
    }
    Ok(())
}

/// Reads the current Unix time in milliseconds (saturating at 0 on the
/// impossible pre-epoch clock — never panics on the emit path).
fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Emits workflow events with a durable-before-observable guarantee.
///
/// Owns the single [`EventIdGen`] — so ids are strictly ordered — and an
/// in-process [`broadcast`] channel for live subscribers. [`EventEmitter::emit`]
/// persists to the append-only log THEN broadcasts, so a received event is
/// always already replayable (AC1).
///
/// **ONE live emitter per `settings.db`.** A new emitter's first emit seeds its
/// generator from the newest id in the log, so an emitter made after an earlier
/// one is gone (a restart) mints after every stored id. The seed is read once:
/// two emitters alive on the SAME db at once can still mint the same id and
/// collide on the log's PK (a loud `event_append` error, not silent). Multiplex
/// every run of a db through this single emitter (`run_id` is an
/// [`Self::emit`] arg), never one-emitter-per-run on a shared db.
///
/// The [`EventIdGen`] lives behind an ASYNC [`Mutex`] held across the whole
/// mint→persist→broadcast critical section: concurrent `emit()` calls on a shared
/// `&self` serialize, so the broadcast delivery order equals the durable id order
/// (a live subscriber folding events in receive-order sees the SAME sequence as
/// `replay-from-"0"`, AC2).
pub struct EventEmitter {
    db: SettingsDb,
    tx: broadcast::Sender<Event>,
    /// `None` until the first emit seeds it from the log's newest id.
    id_gen: Mutex<Option<EventIdGen>>,
}

impl EventEmitter {
    /// Builds an emitter over `db` with a broadcast channel of `capacity`
    /// buffered events (lagging subscribers get `RecvError::Lagged`, never a
    /// silently dropped-without-notice event).
    pub fn new(db: SettingsDb, capacity: usize) -> Self {
        let (tx, _rx) = broadcast::channel(capacity);
        Self {
            db,
            tx,
            id_gen: Mutex::new(None),
        }
    }

    /// The `settings.db` this emitter logs to — the same store a suspended
    /// run's continuation state lives in, so a gate row and the events it cites
    /// can never sit in different databases.
    pub fn settings(&self) -> &SettingsDb {
        &self.db
    }

    /// Subscribes a live receiver. Combine with [`Self::events_after`] replay to
    /// bridge the gap between a historical cursor and the live tail.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }

    /// Declares (or re-positions) a kanban column and returns it.
    ///
    /// # Errors
    /// [`EventError::InvalidDeclaration`] for a blank or padded name, or
    /// [`EventError::Persist`] on a storage failure.
    pub async fn declare_column(&self, name: &str, position: i64) -> Result<Column, EventError> {
        check_key(name)?;
        self.db.vocab_column_declare(name, position).await?;
        Ok(Column::declared(name.to_string()))
    }

    /// Declares (or redeclares) an event name with its scope and the column
    /// it moves a step to, and returns the resolved name.
    ///
    /// # Errors
    /// [`EventError::InvalidDeclaration`] for a blank or padded name,
    /// [`EventError::UndeclaredColumn`] when `column` is not declared, or
    /// [`EventError::Persist`] on a storage failure.
    pub async fn declare_event(
        &self,
        name: &str,
        scope: EventScope,
        column: Option<&Column>,
    ) -> Result<EventName, EventError> {
        check_key(name)?;
        if let Some(col) = column {
            let declared = self.db.vocab_column_list(None).await?;
            if !declared.items.iter().any(|c| c.name == col.as_str()) {
                return Err(EventError::UndeclaredColumn {
                    event: name.to_string(),
                    column: col.as_str().to_string(),
                });
            }
        }
        self.db
            .vocab_event_declare(name, scope.wire(), column.map(Column::as_str))
            .await?;
        self.resolve(name).await
    }

    /// Resolves `name` against the declared vocabulary.
    ///
    /// # Errors
    /// [`EventError::UnknownName`] when `name` is not declared,
    /// [`EventError::InvalidDeclaration`] when its row is unreadable, or
    /// [`EventError::Persist`] on a storage failure.
    pub async fn resolve(&self, name: &str) -> Result<EventName, EventError> {
        let decl = self
            .db
            .vocab_event_get(name)
            .await?
            .ok_or_else(|| EventError::UnknownName(name.to_string()))?;
        EventName::from_decl(&decl)
    }

    /// [`Self::emit`] for a name held as a string.
    ///
    /// # Errors
    /// As [`Self::emit`].
    pub async fn emit_named(
        &self,
        name: &str,
        run_id: Option<String>,
        workflow: Option<String>,
        step_key: Option<String>,
        payload: Json,
    ) -> Result<Event, EventError> {
        let name = self.resolve(name).await?;
        self.emit_resolved(
            name,
            EventTarget {
                run_id,
                workflow,
                step_key,
            },
            None,
            payload,
        )
        .await
    }

    /// Resolves `name` against the declaration, mints an id, PERSISTS the
    /// event (durable), THEN broadcasts it. Returns the minted envelope.
    ///
    /// # Errors
    /// [`EventError::UnknownName`] when `name` is not declared — nothing is
    /// persisted or broadcast. [`EventError::Persist`] if the append fails — in
    /// which case NOTHING is broadcast (no phantom event ever reaches a
    /// subscriber).
    pub async fn emit(
        &self,
        name: EventName,
        run_id: Option<String>,
        workflow: Option<String>,
        step_key: Option<String>,
        payload: Json,
    ) -> Result<Event, EventError> {
        self.emit_caused(name, None, run_id, workflow, step_key, payload)
            .await
    }

    /// [`Self::emit`] recording `caused_by` as the event that caused this one.
    ///
    /// # Errors
    /// As [`Self::emit`]; a `caused_by` absent from the log is refused by the
    /// store as [`EventError::Persist`], so a recorded cause always joins.
    pub async fn emit_caused(
        &self,
        name: EventName,
        caused_by: Option<EventId>,
        run_id: Option<String>,
        workflow: Option<String>,
        step_key: Option<String>,
        payload: Json,
    ) -> Result<Event, EventError> {
        let name = self.resolve(name.wire()).await?;
        self.emit_resolved(
            name,
            EventTarget {
                run_id,
                workflow,
                step_key,
            },
            caused_by,
            payload,
        )
        .await
    }

    /// A generator that mints after the newest id in the log, so a new emitter
    /// over a db an earlier one wrote never repeats or undercuts its ids. An
    /// id this layout does not make (a hand-written test row) seeds nothing.
    async fn seeded_id_gen(&self) -> Result<EventIdGen, EventError> {
        let newest = self.db.event_last_id().await?;
        Ok(newest
            .and_then(|id| EventIdGen::seeded_after(&EventId(id)))
            .unwrap_or_default())
    }

    async fn emit_resolved(
        &self,
        name: EventName,
        target: EventTarget,
        caused_by: Option<EventId>,
        payload: Json,
    ) -> Result<Event, EventError> {
        let EventTarget {
            run_id,
            workflow,
            step_key,
        } = target;
        let ts_ms = now_unix_ms();
        // Hold the async lock across mint→persist→broadcast so concurrent emit()
        // on a shared &self serialize: broadcast delivery order == durable id
        // order (a live receive-order fold matches replay-from-"0", AC2). On a
        // persist error the counter has already advanced — ids stay monotonic,
        // that id value is simply never used (no reuse, still fail-loud).
        let mut slot = self.id_gen.lock().await;
        let mut idgen = match slot.take() {
            Some(idgen) => idgen,
            None => self.seeded_id_gen().await?,
        };
        let id = idgen.next_id(ts_ms);
        *slot = Some(idgen);
        let event = Event {
            id,
            ts_ms,
            scope: name.scope(),
            run_id,
            workflow,
            step_key,
            name,
            payload,
            caused_by,
        };
        // Persist FIRST — durable before observable.
        self.db.event_append(&event.to_row()).await?;
        // THEN broadcast. `send` errors only when there are zero live
        // receivers, which is not an emit failure (the durable log is the
        // source of truth; late subscribers replay it) — hence deliberately
        // ignored.
        let _ = self.tx.send(event.clone());
        Ok(event)
    }

    /// Replays the log for `run` (or the whole log when `run` is `None`) from
    /// `after` (`None`/`"0"` = from the start), draining or reporting
    /// truncation.
    ///
    /// # Errors
    /// [`EventError::Persist`] on a storage failure, [`EventError::UnknownName`]
    /// if a stored row carries a name no longer declared, or
    /// [`EventError::InvalidDeclaration`] for an unreadable declaration.
    pub async fn events_after(
        &self,
        after: Option<&str>,
        run: Option<&str>,
        limit: Option<usize>,
    ) -> Result<EventListing, EventError> {
        let rows = self.db.events_after(after, run, limit).await?;
        let declared = self.declared().await?;
        let mut items = Vec::with_capacity(rows.items.len());
        for row in rows.items {
            items.push(Event::from_row(row, &declared)?);
        }
        Ok(EventListing {
            items,
            truncated: rows.truncated,
        })
    }

    /// Every event whose recorded cause is `cause`, in emission order. Reads the
    /// recorded join only, so an event that merely followed `cause` in the log
    /// is never returned.
    ///
    /// # Errors
    /// As [`Self::events_after`].
    pub async fn caused_by(&self, cause: &EventId) -> Result<Vec<Event>, EventError> {
        let rows = self.db.events_caused_by(cause.as_str()).await?;
        let declared = self.declared().await?;
        rows.into_iter()
            .map(|row| Event::from_row(row, &declared))
            .collect()
    }

    async fn declared(&self) -> Result<BTreeMap<String, EventName>, EventError> {
        let mut declared = BTreeMap::new();
        for decl in self.db.vocab_event_list(None).await?.items {
            declared.insert(decl.name.clone(), EventName::from_decl(&decl)?);
        }
        Ok(declared)
    }
}

/// What an event targets; grouped so the emit path stays one argument per fact.
struct EventTarget {
    run_id: Option<String>,
    workflow: Option<String>,
    step_key: Option<String>,
}

/// A cursored slice of the event log: the events plus whether an explicit
/// `limit` truncated the full set (never a silent cap).
#[derive(Debug, Clone, PartialEq)]
pub struct EventListing {
    /// Events in ascending-id (== emission) order.
    pub items: Vec<Event>,
    /// `true` iff an explicit `limit` cut off further events.
    pub truncated: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// AC4: the golden seed snapshot — the EXACT 22 seed names, in order, and
    /// `wire()` agreeing with `serde` Serialize. Any add/rename/drop of a seed
    /// breaks this on purpose.
    #[test]
    fn golden_event_name_snapshot() {
        const EXPECTED: [&str; 22] = [
            "run_started",
            "run_failed",
            "run_cancelled",
            "workflow_completed",
            "step_scheduled",
            "step_started",
            "step_completed",
            "step_failed",
            "step_retrying",
            "step_skipped",
            "gate_passed",
            "gate_blocked",
            "human_gate_waiting",
            "human_gate_resumed",
            "qa_failed_repeated",
            "audit_discrepancy",
            "fusion_panel_completed",
            "fusion_degraded",
            "agent_spawned",
            "agent_promoted_to_audit",
            "human_gate_expired",
            "conditional_evaluating",
        ];
        assert_eq!(EventName::SEEDED.len(), EXPECTED.len());
        for (name, expect) in EventName::SEEDED.into_iter().zip(EXPECTED) {
            assert_eq!(name.wire(), expect);
            let ser = serde_json::to_value(&name).expect("serialize");
            assert_eq!(ser, json!(expect));
        }
    }

    /// Every seed handle matches its seeded declaration row exactly — scope
    /// AND column — and the seeded vocabulary holds no row without a handle.
    #[tokio::test]
    async fn seed_handles_match_seeded_declarations() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let decls = db.vocab_event_list(None).await.expect("list").items;
        assert_eq!(decls.len(), EventName::SEEDED.len());
        for handle in EventName::SEEDED {
            let decl = decls
                .iter()
                .find(|d| d.name == handle.wire())
                .unwrap_or_else(|| panic!("{} not seeded", handle.wire()));
            let resolved = EventName::from_decl(decl).expect("readable");
            assert_eq!(resolved.scope(), handle.scope(), "{}", handle.wire());
            assert_eq!(
                resolved.board_column(),
                handle.board_column(),
                "{}",
                handle.wire()
            );
        }
    }

    /// An undeclared name — including a seed whose row was retired — is
    /// refused naming it, and nothing reaches the log.
    #[tokio::test]
    async fn undeclared_names_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let emitter = EventEmitter::new(db.clone(), 16);
        for bogus in ["run_start", "RunStarted", "agent_activity", "step"] {
            let err = emitter
                .emit_named(bogus, Some("r".into()), None, None, json!({}))
                .await
                .expect_err("undeclared must be refused");
            assert!(
                matches!(&err, EventError::UnknownName(n) if n == bogus),
                "{err:?}"
            );
        }
        assert!(db.vocab_event_retire("run_started").await.expect("retire"));
        let err = emitter
            .emit(
                EventName::RunStarted,
                Some("r".into()),
                None,
                None,
                json!({}),
            )
            .await
            .expect_err("retired seed must be refused");
        assert!(err.to_string().contains("run_started"), "{err}");
        let log = emitter
            .events_after(None, Some("r"), None)
            .await
            .expect("replay");
        assert!(log.items.is_empty());
    }

    /// AC5: monotonic ids strictly increase — across same-ms bursts (counter
    /// path) AND a backwards clock — and match lexicographic string order.
    #[test]
    fn ids_strictly_ordered_within_run() {
        let mut idgen = EventIdGen::new();
        let mut ids = Vec::new();
        // same-ms burst
        for _ in 0..500 {
            ids.push(idgen.next_id(1000));
        }
        // clock advances
        ids.push(idgen.next_id(1001));
        // clock runs BACKWARDS — still must strictly increase
        ids.push(idgen.next_id(500));
        for w in ids.windows(2) {
            assert!(w[0] < w[1], "id order broke: {:?} !< {:?}", w[0], w[1]);
        }
        // strict uniqueness
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len());
        // lexicographic string order == generation order
        assert_eq!(sorted.iter().map(|i| &i.0).collect::<Vec<_>>(), {
            let mut s: Vec<_> = ids.iter().map(|i| &i.0).collect();
            s.sort();
            s
        });
    }

    /// The minted id is a well-formed hyphenated UUID with version `7` and
    /// variant `0b10` (the `8/9/a/b` nibble).
    #[test]
    fn id_has_uuidv7_shape() {
        let mut idgen = EventIdGen::new();
        let id = idgen.next_id(0x0189_1B2C_3D4E).0;
        assert_eq!(id.len(), 36);
        let bytes = id.as_bytes();
        assert_eq!(bytes[8], b'-');
        assert_eq!(bytes[13], b'-');
        assert_eq!(bytes[18], b'-');
        assert_eq!(bytes[23], b'-');
        // version nibble (first char of 3rd group)
        assert_eq!(bytes[14], b'7');
        // variant nibble (first char of 4th group) ∈ {8,9,a,b}
        assert!(matches!(bytes[19], b'8' | b'9' | b'a' | b'b'));
    }

    /// An id read back gives the pair it was made from; a string the layout
    /// does not make gives none.
    #[test]
    fn a_minted_id_parses_back_to_its_timestamp_and_counter() {
        let pairs = [
            (0_u64, 0_u64),
            (1_000, 7),
            (0x0189_1B2C_3D4E, (1 << 52) + (1 << 46) + 3),
            (0x0FFF_FFFF_FFFF, u64::MAX),
        ];
        for (ms, counter) in pairs {
            let id = format_uuidv7(ms, counter);
            assert_eq!(parse_uuidv7(&id), Some((ms, counter)), "{id}");
        }
        let minted = format_uuidv7(1_000, 7);
        let refused = [
            ("empty", String::new()),
            ("a test's short id", "e1".to_owned()),
            ("upper case", minted.to_uppercase()),
            ("version 4", minted.replacen("-7", "-4", 1)),
            ("no hyphens", minted.replace('-', "")),
            ("last byte set", format!("{}1", &minted[..35])),
        ];
        for (case, id) in refused {
            assert_eq!(parse_uuidv7(&id), None, "{case}: {id}");
        }
    }

    /// A generator seeded from a stored id mints after it for a clock behind,
    /// equal to and ahead of the stored timestamp.
    #[test]
    fn a_seeded_generator_mints_after_the_stored_id() {
        let stored = [(1_000_u64, 0_u64), (1_000, 41), (0x0189_1B2C_3D4E, 1 << 46)];
        for (ms, counter) in stored {
            let stored = EventId(format_uuidv7(ms, counter));
            for (clock, now) in [("behind", ms - 1), ("equal", ms), ("ahead", ms + 1)] {
                let mut idgen = EventIdGen::seeded_after(&stored)
                    .unwrap_or_else(|| panic!("{stored:?} is a minted id"));
                let next = idgen.next_id(now);
                assert!(next > stored, "clock {clock}: {next:?} !> {stored:?}");
            }
        }
    }

    /// A new emitter over a log that already holds events mints after the
    /// newest one at once: after a burst from an emitter just dropped, and after
    /// an event from a clock a day ahead.
    #[tokio::test]
    async fn a_new_emitter_mints_after_the_newest_stored_id() {
        async fn emit_one(emitter: &EventEmitter) -> Result<Event, EventError> {
            emitter
                .emit(
                    EventName::StepStarted,
                    Some("r1".into()),
                    Some("wf".into()),
                    Some("a".into()),
                    json!({}),
                )
                .await
        }
        let db = SettingsDb::open_in_memory().await.expect("open");

        let first = EventEmitter::new(db.clone(), 16);
        let mut newest = None;
        for _ in 0..64 {
            newest = Some(emit_one(&first).await.expect("first emitter").id);
        }
        drop(first);
        let newest = newest.expect("the burst emitted");
        let second = EventEmitter::new(db.clone(), 16);
        let next = emit_one(&second)
            .await
            .expect("a new emitter mints no id the log holds");
        assert!(next.id > newest, "{:?} !> {newest:?}", next.id);
        drop(second);

        let ahead_ms = now_unix_ms() + 86_400_000;
        let ahead = EventIdGen::new().next_id(ahead_ms);
        db.event_append(&EventRow {
            id: ahead.as_str().to_owned(),
            ts_ms: i64::try_from(ahead_ms).expect("fits"),
            scope: "step".to_owned(),
            run_id: Some("r1".to_owned()),
            workflow: Some("wf".to_owned()),
            step_key: Some("a".to_owned()),
            name: "step_started".to_owned(),
            payload: json!({}),
            caused_by: None,
        })
        .await
        .expect("log an event from a clock ahead");
        let third = EventEmitter::new(db, 16);
        let next = emit_one(&third)
            .await
            .expect("a new emitter mints no id the log holds");
        assert!(next.id > ahead, "{:?} !> {ahead:?}", next.id);
    }

    /// AC1: persist-then-broadcast — a subscriber that receives an event can
    /// immediately replay it from the durable log (durable before observable).
    #[tokio::test]
    async fn persist_then_broadcast_ordering() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let emitter = EventEmitter::new(db, 16);
        let mut rx = emitter.subscribe();

        let sent = emitter
            .emit(
                EventName::StepStarted,
                Some("r1".into()),
                Some("wf".into()),
                Some("a".into()),
                json!({"k": 1}),
            )
            .await
            .expect("emit");

        let got = rx.recv().await.expect("recv");
        assert_eq!(got, sent);
        assert_eq!(got.name.board_column(), Some(Column::Running));
        // By the time the broadcast is observed, the event is already durable.
        let replay = emitter
            .events_after(Some("0"), Some("r1"), None)
            .await
            .expect("replay");
        assert_eq!(replay.items, vec![sent]);
    }

    /// AC2: `events_after(cursor)` is monotonic and replay-from-"0" returns the
    /// full run stream in emission order.
    #[tokio::test]
    async fn events_after_monotonic_and_full_replay() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let emitter = EventEmitter::new(db, 64);
        let mut emitted = Vec::new();
        for i in 0..10 {
            let e = emitter
                .emit(
                    EventName::StepScheduled,
                    Some("r".into()),
                    None,
                    Some(format!("s{i}")),
                    json!({}),
                )
                .await
                .expect("emit");
            emitted.push(e);
        }
        let all = emitter
            .events_after(Some("0"), Some("r"), None)
            .await
            .expect("all");
        assert_eq!(all.items, emitted);
        // cursor past the 4th id yields exactly the strictly-later tail.
        let cursor = emitted[3].id.as_str();
        let tail = emitter
            .events_after(Some(cursor), Some("r"), None)
            .await
            .expect("tail");
        assert_eq!(tail.items, emitted[4..].to_vec());
    }

    /// Concurrent `emit()` on a shared `&self` must broadcast in strict id order
    /// (locks the async-lock-across-critical-section fix): a live subscriber
    /// folding in receive-order sees the same sequence as replay-from-"0", so no
    /// board column can reorder (e.g. StepStarted delivered after StepCompleted).
    #[tokio::test]
    async fn concurrent_emit_broadcasts_in_id_order() {
        use std::sync::Arc;
        let db = SettingsDb::open_in_memory().await.expect("open");
        let emitter = Arc::new(EventEmitter::new(db, 1024));
        let mut rx = emitter.subscribe();
        let mut handles = Vec::new();
        for i in 0..64u32 {
            let em = Arc::clone(&emitter);
            handles.push(tokio::spawn(async move {
                em.emit(
                    EventName::StepStarted,
                    Some("r".into()),
                    None,
                    Some(format!("s{i}")),
                    json!({}),
                )
                .await
                .expect("emit");
            }));
        }
        for h in handles {
            h.await.expect("join");
        }
        // capacity (1024) >> 64 ⇒ no Lagged; broadcast is FIFO per receiver, so
        // receive order == send order == (under the lock) id order.
        let mut prev: Option<EventId> = None;
        for _ in 0..64 {
            let ev = rx.recv().await.expect("recv");
            if let Some(p) = &prev {
                assert!(
                    *p < ev.id,
                    "broadcast out of id order: {:?} !< {:?}",
                    p,
                    ev.id
                );
            }
            prev = Some(ev.id);
        }
        // And the durable log agrees with what was broadcast.
        let all = emitter
            .events_after(Some("0"), Some("r"), None)
            .await
            .expect("all");
        assert_eq!(all.items.len(), 64);
    }
}
