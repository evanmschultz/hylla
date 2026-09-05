//! Typed workflow event taxonomy + envelope + persist-then-broadcast emitter
//! (WAVE2 W4, DL-10 OQ6; DES-183's agent-honesty surface).
//!
//! The taxonomy is a CLOSED enum ([`EventName`], 20 variants, snake_case wire
//! strings, NO `serde(alias)`) — an unknown wire string fails to deserialize
//! rather than being coerced, and a golden snapshot test locks the exact set.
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

use std::time::{SystemTime, UNIX_EPOCH};

use hylla_settings::{EventRow, SettingsDb, SettingsError};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use thiserror::Error;
use tokio::sync::{Mutex, broadcast};

/// Closed workflow event taxonomy (DL-10 OQ6). Serializes to the exact
/// snake_case wire strings in [`EventName::wire`]; deliberately NO aliases —
/// an off-taxonomy string is a hard deserialize error (fail-loud).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventName {
    /// A workflow run began.
    RunStarted,
    /// A run terminated in failure.
    RunFailed,
    /// A run was cancelled (operator/tree-kill).
    RunCancelled,
    /// A run's workflow reached its terminal node successfully.
    WorkflowCompleted,
    /// A step became schedulable (deps satisfied).
    StepScheduled,
    /// A step began executing.
    StepStarted,
    /// A step finished successfully.
    StepCompleted,
    /// A step failed.
    StepFailed,
    /// A failed step is being retried.
    StepRetrying,
    /// A step was skipped (conditional/unreachable).
    StepSkipped,
    /// A gate cleared, unblocking its step.
    GatePassed,
    /// A gate blocked its step.
    GateBlocked,
    /// A human-approval gate is waiting for input.
    HumanGateWaiting,
    /// A human-approval gate was resumed.
    HumanGateResumed,
    /// QA failed the configured repeat threshold (MAST signal).
    QaFailedRepeated,
    /// An agent's self-report diverged from its audited tool-call stream.
    AuditDiscrepancy,
    /// A fusion panel finished composing.
    FusionPanelCompleted,
    /// Fusion ran in a degraded mode (e.g. fell back to naive).
    FusionDegraded,
    /// Hylla spawned an isolated agent (RunDir; §14.1 linkage).
    AgentSpawned,
    /// A completed agent's transcript was promoted to audit.db (§14.5).
    AgentPromotedToAudit,
}

impl EventName {
    /// Every variant — the golden set (order = taxonomy grouping). Used by the
    /// snapshot test and any exhaustive iteration.
    pub const ALL: [EventName; 20] = [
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
    ];

    /// The canonical snake_case wire string. Single source shared with `serde`
    /// (a test asserts `wire()` and `Serialize` agree, so the two can never
    /// drift into an accidental alias).
    pub fn wire(&self) -> &'static str {
        match self {
            EventName::RunStarted => "run_started",
            EventName::RunFailed => "run_failed",
            EventName::RunCancelled => "run_cancelled",
            EventName::WorkflowCompleted => "workflow_completed",
            EventName::StepScheduled => "step_scheduled",
            EventName::StepStarted => "step_started",
            EventName::StepCompleted => "step_completed",
            EventName::StepFailed => "step_failed",
            EventName::StepRetrying => "step_retrying",
            EventName::StepSkipped => "step_skipped",
            EventName::GatePassed => "gate_passed",
            EventName::GateBlocked => "gate_blocked",
            EventName::HumanGateWaiting => "human_gate_waiting",
            EventName::HumanGateResumed => "human_gate_resumed",
            EventName::QaFailedRepeated => "qa_failed_repeated",
            EventName::AuditDiscrepancy => "audit_discrepancy",
            EventName::FusionPanelCompleted => "fusion_panel_completed",
            EventName::FusionDegraded => "fusion_degraded",
            EventName::AgentSpawned => "agent_spawned",
            EventName::AgentPromotedToAudit => "agent_promoted_to_audit",
        }
    }

    /// Parses a wire string back to a name; unknown = fail-loud (no coercion).
    ///
    /// # Errors
    /// [`EventError::UnknownName`] for any off-taxonomy string.
    pub fn from_wire(s: &str) -> Result<EventName, EventError> {
        EventName::ALL
            .into_iter()
            .find(|n| n.wire() == s)
            .ok_or_else(|| EventError::UnknownName(s.to_string()))
    }

    /// The coarse [`EventScope`] this name belongs to — the single source of
    /// the denormalized `scope` filter column (derived from `name`, never
    /// stored independently).
    pub fn scope(&self) -> EventScope {
        match self {
            EventName::RunStarted
            | EventName::RunFailed
            | EventName::RunCancelled
            | EventName::WorkflowCompleted => EventScope::Run,
            EventName::StepScheduled
            | EventName::StepStarted
            | EventName::StepCompleted
            | EventName::StepFailed
            | EventName::StepRetrying
            | EventName::StepSkipped => EventScope::Step,
            EventName::GatePassed
            | EventName::GateBlocked
            | EventName::HumanGateWaiting
            | EventName::HumanGateResumed => EventScope::Gate,
            EventName::QaFailedRepeated | EventName::AuditDiscrepancy => EventScope::Verification,
            EventName::FusionPanelCompleted | EventName::FusionDegraded => EventScope::Fusion,
            EventName::AgentSpawned | EventName::AgentPromotedToAudit => EventScope::Agent,
        }
    }
}

/// Coarse event scope — a cheap subscription filter axis, always derived from
/// [`EventName::scope`] (never an independent field).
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

/// One workflow event envelope (DL-10 OQ6). `scope` is derived from `name`;
/// `run_id`/`workflow`/`step_key` are present only when the event targets them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    /// The closed-taxonomy event name.
    pub name: EventName,
    /// Arbitrary per-event JSON payload.
    pub payload: Json,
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
        }
    }

    /// Reconstructs an envelope from a stored [`EventRow`]. `scope` is
    /// RECOMPUTED from `name` (its single source), so a stale/tampered scope
    /// column can never desync the typed envelope.
    ///
    /// # Errors
    /// [`EventError::UnknownName`] if the stored `name` is off-taxonomy.
    pub fn from_row(row: EventRow) -> Result<Event, EventError> {
        let name = EventName::from_wire(&row.name)?;
        Ok(Event {
            id: EventId(row.id),
            ts_ms: row.ts_ms as u64,
            scope: name.scope(),
            run_id: row.run_id,
            workflow: row.workflow,
            step_key: row.step_key,
            name,
            payload: row.payload,
        })
    }
}

/// Failures emitting or reconstructing an [`Event`].
#[derive(Debug, Error)]
pub enum EventError {
    /// Persisting the event to `settings.db` failed.
    #[error("event persistence failed: {0}")]
    Persist(#[from] SettingsError),
    /// A stored `name` string is not in the closed taxonomy — surfaced loud
    /// rather than coerced to a default variant.
    #[error("unknown event name {0:?} (off-taxonomy)")]
    UnknownName(String),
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
/// **ONE emitter per `settings.db`.** [`EventId`]s are namespaced ONLY by the
/// generator (ms + per-generator counter, no run/emitter identity in the id) —
/// two emitters over the SAME db whose first emit lands in the same ms would both
/// mint `counter=0` and collide on the log's PK (a loud `event_append` error, not
/// silent). Multiplex every run of a db through this single emitter (`run_id` is
/// an [`Self::emit`] arg), never one-emitter-per-run on a shared db.
///
/// The [`EventIdGen`] lives behind an ASYNC [`Mutex`] held across the whole
/// mint→persist→broadcast critical section: concurrent `emit()` calls on a shared
/// `&self` serialize, so the broadcast delivery order equals the durable id order
/// (a live subscriber folding events in receive-order sees the SAME sequence as
/// `replay-from-"0"`, AC2).
pub struct EventEmitter {
    db: SettingsDb,
    tx: broadcast::Sender<Event>,
    id_gen: Mutex<EventIdGen>,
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
            id_gen: Mutex::new(EventIdGen::new()),
        }
    }

    /// Subscribes a live receiver. Combine with [`Self::events_after`] replay to
    /// bridge the gap between a historical cursor and the live tail.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }

    /// Mints an id, PERSISTS the event (durable), THEN broadcasts it. Returns
    /// the minted envelope.
    ///
    /// # Errors
    /// [`EventError::Persist`] if the append fails — in which case NOTHING is
    /// broadcast (no phantom event ever reaches a subscriber).
    pub async fn emit(
        &self,
        name: EventName,
        run_id: Option<String>,
        workflow: Option<String>,
        step_key: Option<String>,
        payload: Json,
    ) -> Result<Event, EventError> {
        let ts_ms = now_unix_ms();
        // Hold the async lock across mint→persist→broadcast so concurrent emit()
        // on a shared &self serialize: broadcast delivery order == durable id
        // order (a live receive-order fold matches replay-from-"0", AC2). On a
        // persist error the counter has already advanced — ids stay monotonic,
        // that id value is simply never used (no reuse, still fail-loud).
        let mut idgen = self.id_gen.lock().await;
        let id = idgen.next_id(ts_ms);
        let event = Event {
            id,
            ts_ms,
            scope: name.scope(),
            run_id,
            workflow,
            step_key,
            name,
            payload,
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
    /// truncation per SPEC §1.1.22.
    ///
    /// # Errors
    /// [`EventError::Persist`] on a storage failure, or [`EventError::UnknownName`]
    /// if a stored row carries an off-taxonomy name.
    pub async fn events_after(
        &self,
        after: Option<&str>,
        run: Option<&str>,
        limit: Option<usize>,
    ) -> Result<EventListing, EventError> {
        let rows = self.db.events_after(after, run, limit).await?;
        let mut items = Vec::with_capacity(rows.items.len());
        for row in rows.items {
            items.push(Event::from_row(row)?);
        }
        Ok(EventListing {
            items,
            truncated: rows.truncated,
        })
    }
}

/// A cursored slice of the event log: the events plus whether an explicit
/// `limit` truncated the full set (SPEC §1.1.22, never a silent cap).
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

    /// AC4: the golden wire-string snapshot — the EXACT 20 taxonomy names, in
    /// order, and `wire()` agreeing with `serde` Serialize (no accidental alias
    /// or drift). Any add/rename/drop breaks this on purpose.
    #[test]
    fn golden_event_name_snapshot() {
        const EXPECTED: [&str; 20] = [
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
        ];
        assert_eq!(EventName::ALL.len(), EXPECTED.len());
        for (name, expect) in EventName::ALL.into_iter().zip(EXPECTED) {
            assert_eq!(name.wire(), expect);
            // serde Serialize MUST match wire() exactly (single source).
            let ser = serde_json::to_value(name).expect("serialize");
            assert_eq!(ser, json!(expect));
            // round-trips through from_wire + Deserialize.
            assert_eq!(EventName::from_wire(expect).expect("from_wire"), name);
            let de: EventName = serde_json::from_value(json!(expect)).expect("deserialize");
            assert_eq!(de, name);
        }
    }

    /// No aliases: an off-taxonomy string fails both `from_wire` and serde.
    #[test]
    fn off_taxonomy_names_rejected() {
        for bogus in ["run_start", "RunStarted", "agent_activity", "step", ""] {
            assert!(matches!(
                EventName::from_wire(bogus),
                Err(EventError::UnknownName(_))
            ));
            let de: Result<EventName, _> = serde_json::from_value(json!(bogus));
            assert!(de.is_err(), "serde must reject {bogus:?}");
        }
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
