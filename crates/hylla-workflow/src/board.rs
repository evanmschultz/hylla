//! Kanban board = versioned PURE fold of workflow events → column state
//! (WAVE2 W4, DL-10 OQ6).
//!
//! The board is a deterministic projection: [`Board::fold`] over any ordered
//! event slice yields the same result as replaying the durable log (so a FE can
//! rebuild it from `events_after("0")`), and every step instance sits in
//! EXACTLY one column (a `BTreeMap<step_key, Column>` enforces single-column by
//! construction). `version` counts folded events, giving a monotonic marker the
//! FE can compare without diffing the whole board.
//!
//! Only events whose DECLARATION names a column move a step
//! ([`crate::EventName::board_column`]); every other event advances `version` but
//! touches no column — the fold never invents state.

use std::borrow::Cow;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::event::Event;

/// A kanban column, as declared in `settings.db`'s `workflow_board_columns`.
/// Serializes as its bare name.
///
/// The associated constants are handles for the shipped seed columns; any
/// other column exists only by declaration
/// ([`crate::EventEmitter::declare_column`]).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Column(Cow<'static, str>);

/// Seed handles, variant-cased so call sites read as the columns they name.
#[allow(non_upper_case_globals)]
impl Column {
    /// Known but not yet schedulable. No seeded event names it, so the fold
    /// cannot place a step here — the engine seeds it from the def.
    pub const Backlog: Column = Column(Cow::Borrowed("backlog"));
    /// Deps satisfied / scheduled / cleared to run.
    pub const Ready: Column = Column(Cow::Borrowed("ready"));
    /// Currently executing.
    pub const Running: Column = Column(Cow::Borrowed("running"));
    /// Held by a (non-human) gate.
    pub const Blocked: Column = Column(Cow::Borrowed("blocked"));
    /// Held awaiting human approval.
    pub const WaitingOnHuman: Column = Column(Cow::Borrowed("waiting_on_human"));
    /// Terminated in failure.
    pub const Failed: Column = Column(Cow::Borrowed("failed"));
    /// Skipped (conditional/unreachable).
    pub const Skipped: Column = Column(Cow::Borrowed("skipped"));
    /// Completed successfully.
    pub const Done: Column = Column(Cow::Borrowed("done"));
}

impl Column {
    /// A column taken from a declaration row.
    pub(crate) fn declared(name: String) -> Column {
        Column(Cow::Owned(name))
    }

    /// The column's declared name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A versioned kanban board — the pure fold of a workflow's events. Every
/// tracked step instance is in exactly one [`Column`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    /// Count of events folded (monotonic; cheap change marker for the FE).
    version: u64,
    /// step_key → its single current column. `BTreeMap` = deterministic
    /// iteration + single-column-per-step by construction.
    columns: BTreeMap<String, Column>,
}

impl Board {
    /// An empty board (version 0, no steps).
    pub fn new() -> Self {
        Self::default()
    }

    /// Folds one event: always advances `version`; moves a step's column iff
    /// the event both targets a `step_key` and maps to a column
    /// ([`crate::EventName::board_column`]). No other state is invented.
    pub fn apply(&mut self, event: &Event) {
        self.version = self.version.wrapping_add(1);
        if let (Some(col), Some(step_key)) = (event.name.board_column(), event.step_key.as_deref())
        {
            self.columns.insert(step_key.to_string(), col);
        }
    }

    /// Pure fold of an ordered event slice into a board. Deterministic:
    /// `fold(evs) == { let mut b = Board::new(); for e in evs { b.apply(e) } b }`,
    /// and replaying the durable log reproduces the identical board.
    ///
    /// **Caller MUST pre-scope `events` to a SINGLE run** (e.g.
    /// `EventEmitter::events_after(cursor, Some(run_id), ..)`). `step_key` is only
    /// unique within a run, so folding multiple runs collides identical keys into
    /// one column (last-writer-wins) — a cross-run corruption, not a truncation.
    pub fn fold<'a>(events: impl IntoIterator<Item = &'a Event>) -> Board {
        let mut board = Board::new();
        for event in events {
            board.apply(event);
        }
        board
    }

    /// This step's current column, if it has been placed.
    pub fn column_of(&self, step_key: &str) -> Option<Column> {
        self.columns.get(step_key).cloned()
    }

    /// The full step → column map (deterministic order).
    pub fn columns(&self) -> &BTreeMap<String, Column> {
        &self.columns
    }

    /// The fold version (number of events applied).
    pub fn version(&self) -> u64 {
        self.version
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{EventEmitter, EventError, EventId, EventName, EventScope};
    use hylla_settings::SettingsDb;
    use serde_json::json;

    /// THE NAMED TEST: a user declares `question_asked` -> "Needs Evan";
    /// emitting it succeeds and the fold of the replayed log puts the step in
    /// "Needs Evan"; an undeclared name is refused with an error naming it.
    #[tokio::test]
    async fn declared_event_folds_into_declared_column() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let emitter = EventEmitter::new(db, 16);
        let needs_evan = emitter
            .declare_column("Needs Evan", 8)
            .await
            .expect("declare column");
        emitter
            .declare_event("question_asked", EventScope::Gate, Some(&needs_evan))
            .await
            .expect("declare event");

        emitter
            .emit_named(
                "step_started",
                Some("r".into()),
                Some("wf".into()),
                Some("ask".into()),
                json!({}),
            )
            .await
            .expect("emit seed");
        emitter
            .emit_named(
                "question_asked",
                Some("r".into()),
                Some("wf".into()),
                Some("ask".into()),
                json!({"question": "ship it?"}),
            )
            .await
            .expect("emit declared");

        let log = emitter
            .events_after(None, Some("r"), None)
            .await
            .expect("replay");
        let board = Board::fold(&log.items);
        assert_eq!(
            board.column_of("ask").as_ref().map(Column::as_str),
            Some("Needs Evan")
        );
        let wire = serde_json::to_value(&board).expect("serialize");
        assert_eq!(wire["columns"]["ask"], json!("Needs Evan"));

        let err = emitter
            .emit_named("never_declared", Some("r".into()), None, None, json!({}))
            .await
            .expect_err("undeclared must be refused");
        assert!(
            matches!(&err, EventError::UnknownName(n) if n == "never_declared"),
            "{err:?}"
        );
        assert!(err.to_string().contains("never_declared"), "{err}");
    }

    /// A declaration naming an undeclared column is refused before any write.
    #[tokio::test]
    async fn event_naming_undeclared_column_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let emitter = EventEmitter::new(db.clone(), 16);
        let ghost = Column::declared("Nowhere".into());
        let err = emitter
            .declare_event("question_asked", EventScope::Gate, Some(&ghost))
            .await
            .expect_err("undeclared column");
        assert!(
            matches!(&err, EventError::UndeclaredColumn { column, .. } if column == "Nowhere"),
            "{err:?}"
        );
        assert!(
            db.vocab_event_get("question_asked")
                .await
                .expect("get")
                .is_none()
        );
    }

    /// Builds a step-targeted event (id order = insertion order via caller).
    fn step_event(id: &str, step: &str, name: EventName) -> Event {
        Event {
            id: EventId(id.into()),
            ts_ms: 0,
            scope: name.scope(),
            run_id: Some("r".into()),
            workflow: Some("wf".into()),
            step_key: Some(step.into()),
            name,
            payload: json!({}),
            caused_by: None,
        }
    }

    /// Lifecycle transitions land each step in its expected terminal column.
    #[test]
    fn lifecycle_transitions() {
        let evs = vec![
            step_event("01", "a", EventName::StepScheduled),
            step_event("02", "a", EventName::StepStarted),
            step_event("03", "a", EventName::StepCompleted),
            step_event("04", "b", EventName::StepScheduled),
            step_event("05", "b", EventName::GateBlocked),
            step_event("06", "b", EventName::HumanGateWaiting),
            step_event("07", "b", EventName::HumanGateResumed),
            step_event("08", "c", EventName::StepStarted),
            step_event("09", "c", EventName::StepFailed),
            step_event("10", "c", EventName::StepRetrying),
            step_event("11", "d", EventName::StepSkipped),
        ];
        let board = Board::fold(&evs);
        assert_eq!(board.column_of("a"), Some(Column::Done));
        assert_eq!(board.column_of("b"), Some(Column::Running)); // resumed
        assert_eq!(board.column_of("c"), Some(Column::Ready)); // retrying re-queues
        assert_eq!(board.column_of("d"), Some(Column::Skipped));
        assert_eq!(board.version(), 11);
        // every step is in exactly one column
        assert_eq!(board.columns().len(), 4);
    }

    /// Run-level + annotation events advance version but move no column.
    #[test]
    fn non_step_events_invent_no_state() {
        let run_ev = |id: &str, name: EventName| Event {
            id: EventId(id.into()),
            ts_ms: 0,
            scope: name.scope(),
            run_id: Some("r".into()),
            workflow: Some("wf".into()),
            step_key: None,
            name,
            payload: json!({}),
            caused_by: None,
        };
        let evs = vec![
            run_ev("01", EventName::RunStarted),
            run_ev("02", EventName::AgentSpawned),
            run_ev("03", EventName::FusionPanelCompleted),
            run_ev("04", EventName::WorkflowCompleted),
        ];
        let board = Board::fold(&evs);
        assert!(board.columns().is_empty());
        assert_eq!(board.version(), 4);
    }

    /// AC3 property test: over many pseudo-random event sequences the fold is
    /// deterministic, incremental `apply` == batch `fold`, and every touched
    /// step sits in EXACTLY one column. Uses a fixed-seed LCG (no proptest dep)
    /// so failures reproduce byte-for-byte.
    #[test]
    fn kanban_fold_is_deterministic_and_single_column() {
        // Step-targeting names only (the ones that place a step in a column).
        let names = [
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
            // include some non-placing events to exercise the None arm
            EventName::RunStarted,
            EventName::FusionDegraded,
        ];
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15; // fixed seed
        let mut next = || {
            // SplitMix64-style step — deterministic pseudo-randomness.
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };

        for _ in 0..200 {
            let len = (next() % 40) as usize;
            let mut evs = Vec::with_capacity(len);
            for i in 0..len {
                let name = names[(next() as usize) % names.len()].clone();
                let step = format!("s{}", next() % 6);
                // Monotonic id from the sequence index (fold only needs order).
                evs.push(step_event(&format!("{i:04}"), &step, name));
            }
            // Determinism: two folds of the same slice are identical.
            let b1 = Board::fold(&evs);
            let b2 = Board::fold(&evs);
            assert_eq!(b1, b2);
            // Incremental apply == batch fold.
            let mut b3 = Board::new();
            for e in &evs {
                b3.apply(e);
            }
            assert_eq!(b1, b3);
            // Version == event count.
            assert_eq!(b1.version(), len as u64);
            // Every mapped column is one a folded event named AND each step
            // appears once (BTreeMap key uniqueness = single-column invariant).
            for col in b1.columns().values() {
                assert!(
                    names.iter().any(|n| n.board_column().as_ref() == Some(col)),
                    "{col:?} invented"
                );
            }
        }
    }

    /// The board serializes with the documented snake_case column wire strings.
    #[test]
    fn board_columns_serialize_snake_case() {
        let evs = vec![step_event("01", "a", EventName::HumanGateWaiting)];
        let board = Board::fold(&evs);
        let v = serde_json::to_value(&board).expect("serialize");
        assert_eq!(v["columns"]["a"], json!("waiting_on_human"));
        assert_eq!(v["version"], json!(1));
    }
}
