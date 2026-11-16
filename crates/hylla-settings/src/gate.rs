//! The `workflow_gates` repo: durable continuation state for a workflow run
//! suspended at a declared human gate.
//!
//! A suspended run holds no process: the step results it already produced live
//! in the engine's step cache, and THIS row is the rest of what a restarted
//! process needs — who was asked, when the declared timeout lapses, and how the
//! gate was settled. Losing it would lose the run, so the engine writes it
//! before reporting the suspension.
//!
//! Settlement is a guarded transition out of `waiting` ([`SettingsDb::gate_settle`]):
//! a gate is answered OR expired, exactly once, so a late answer racing the
//! timeout cannot both resume the run and fire the expiry action.
//!
//! Like [`workflow`](crate::workflow), this repo is unaware of the DAG shape
//! (`hylla-settings` cannot see `hylla-workflow`): `on_expiry` and `answer` are
//! opaque JSON gated by `CHECK(json_valid)`.

use serde_json::Value as Json;

use crate::db::{Row, Value};
use crate::retry::{count_returned_with_lock_retry, execute_with_lock_retry};
use crate::util::{self, Listing};
use crate::{SealDriverError, SettingsDb, SettingsError};

/// Where a gate stands. `Waiting` is the only state a settlement may leave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateStatus {
    /// Suspended; neither answered nor expired.
    Waiting,
    /// The recipient's answer was recorded.
    Answered,
    /// The declared timeout lapsed with no answer.
    Expired,
}

impl GateStatus {
    /// The stored wire string.
    pub fn wire(self) -> &'static str {
        match self {
            GateStatus::Waiting => "waiting",
            GateStatus::Answered => "answered",
            GateStatus::Expired => "expired",
        }
    }

    fn from_wire(s: &str) -> Result<Self, SettingsError> {
        match s {
            "waiting" => Ok(GateStatus::Waiting),
            "answered" => Ok(GateStatus::Answered),
            "expired" => Ok(GateStatus::Expired),
            other => Err(SettingsError::CorruptRow(format!(
                "workflow_gates.status {other:?} is not a gate state"
            ))),
        }
    }
}

/// What the engine records when a run suspends at a gate.
#[derive(Debug, Clone, PartialEq)]
pub struct GateOpen {
    /// Owning run id.
    pub run_id: String,
    /// The gated step's `/`-joined instance path.
    pub step_key: String,
    /// The definition id the run was driven from; a resume under another
    /// definition is refused against it.
    pub workflow_id: String,
    /// Declared recipient.
    pub recipient: String,
    /// Declared timeout.
    pub timeout_ms: i64,
    /// Absolute Unix-ms deadline the timeout resolves to.
    pub deadline_ms: i64,
    /// Declared expiry action, as the definition spelled it.
    pub on_expiry: Json,
    /// The `human_gate_waiting` event that opened the gate.
    pub waiting_event: String,
}

/// What a run was driven with, pinned so a resume of any of its gates can refuse
/// anything else: a different seed re-keys every conditional's cache, and a
/// changed definition runs steps nobody suspended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayBinding {
    /// The run's replay seed.
    pub hook_seed: u64,
    /// SHA-256 hex of the exact definition the run executed. Opaque here: this
    /// crate cannot see the definition type, so the caller owns the digest.
    pub definition_hash: String,
}

/// One `workflow_gates` row.
#[derive(Debug, Clone, PartialEq)]
pub struct GateRow {
    /// Everything recorded at suspension.
    pub open: GateOpen,
    /// Current state.
    pub status: GateStatus,
    /// The recorded answer; `Some` only once answered.
    pub answer: Option<Json>,
    /// The event that settled the gate (the answer, or the expiry).
    pub settled_event: Option<String>,
    /// Row uuid.
    pub uuid: String,
}

const COLUMNS: &str = "run_id, step_key, workflow_id, recipient, timeout_ms, deadline_ms, \
                       on_expiry, waiting_event, status, answer, settled_event, uuid";

/// SQLite INTEGER is signed; the seed round-trips bit-for-bit through the cast.
fn seed_to_sql(seed: u64) -> i64 {
    seed as i64
}

fn seed_from_sql(stored: i64) -> u64 {
    stored as u64
}

impl SettingsDb {
    /// Records a newly suspended gate in state `waiting`.
    ///
    /// Insert-only: a second open of the same `(run_id, step_key)` is a PK
    /// violation, surfaced loud rather than silently re-arming a settled gate.
    ///
    /// # Errors
    /// JSON serialization or driver failures, including the PK collision and a
    /// `waiting_event` absent from the event log (foreign key).
    pub async fn gate_open(&self, gate: &GateOpen) -> Result<(), SettingsError> {
        let params = vec![
            Value::Text(gate.run_id.clone()),
            Value::Text(gate.step_key.clone()),
            Value::Text(gate.workflow_id.clone()),
            Value::Text(gate.recipient.clone()),
            Value::Integer(gate.timeout_ms),
            Value::Integer(gate.deadline_ms),
            Value::Text(serde_json::to_string(&gate.on_expiry)?),
            Value::Text(gate.waiting_event.clone()),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO workflow_gates \
                     (run_id, step_key, workflow_id, recipient, timeout_ms, deadline_ms, \
                      on_expiry, waiting_event, status) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'waiting')",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// Fetches one gate; miss = `Ok(None)`.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn gate_get(
        &self,
        run_id: &str,
        step_key: &str,
    ) -> Result<Option<GateRow>, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                &format!(
                    "SELECT {COLUMNS} FROM workflow_gates WHERE run_id = ?1 AND step_key = ?2"
                ),
                [
                    Value::Text(run_id.to_string()),
                    Value::Text(step_key.to_string()),
                ],
            )
            .await
            .seal()?;
        match rows.next() {
            Some(row) => Ok(Some(row_to_gate(&row)?)),
            None => Ok(None),
        }
    }

    /// Moves a `waiting` gate to `status` (never `Waiting`), recording the
    /// settling event and, for an answer, its text. Returns `false` when the
    /// gate was not waiting — absent or already settled — so exactly one of a
    /// racing answer and expiry wins.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] when asked to settle INTO `waiting`; JSON
    /// or driver failures, including a `settled_event` absent from the log.
    pub async fn gate_settle(
        &self,
        run_id: &str,
        step_key: &str,
        status: GateStatus,
        answer: Option<&Json>,
        settled_event: &str,
    ) -> Result<bool, SettingsError> {
        if status == GateStatus::Waiting {
            return Err(SettingsError::CorruptRow(
                "a gate cannot be settled into the waiting state".into(),
            ));
        }
        let answer_text = match answer {
            Some(a) => Value::Text(serde_json::to_string(a)?),
            None => Value::Null,
        };
        let params = vec![
            Value::Text(run_id.to_string()),
            Value::Text(step_key.to_string()),
            Value::Text(status.wire().to_string()),
            answer_text,
            Value::Text(settled_event.to_string()),
        ];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "UPDATE workflow_gates SET status = ?3, answer = ?4, settled_event = ?5 \
                     WHERE run_id = ?1 AND step_key = ?2 AND status = 'waiting' \
                     RETURNING run_id",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// Every `waiting` gate, soonest deadline first — what a restarted process
    /// reads to find the runs it must resume or expire. Drains by default; an
    /// explicit limit truncates and reports it (no silent caps).
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn gate_list_waiting(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<GateRow>, SettingsError> {
        util::list_drained(
            self.conn(),
            &format!(
                "SELECT {COLUMNS} FROM workflow_gates WHERE status = 'waiting' \
                 ORDER BY deadline_ms, run_id, step_key"
            ),
            limit,
            row_to_gate,
        )
        .await
    }

    /// Records `binding` as the replay binding of `run_id`, once. Every gate the
    /// run opens afterwards carries it.
    ///
    /// Write-once: a run already bound keeps its binding, and the binding ON
    /// RECORD is returned, so the caller compares and refuses a re-key rather
    /// than this store silently keeping either side.
    ///
    /// # Errors
    /// Driver failures, including a blank `run_id` or `definition_hash` refused
    /// by the column CHECKs.
    pub async fn run_replay_bind(
        &self,
        run_id: &str,
        binding: &ReplayBinding,
    ) -> Result<ReplayBinding, SettingsError> {
        let params = vec![
            Value::Text(run_id.to_string()),
            Value::Integer(seed_to_sql(binding.hook_seed)),
            Value::Text(binding.definition_hash.clone()),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO workflow_run_replay (run_id, hook_seed, definition_hash) \
                     VALUES (?1, ?2, ?3) ON CONFLICT(run_id) DO NOTHING",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        self.run_replay_get(run_id).await?.ok_or_else(|| {
            SettingsError::CorruptRow(format!(
                "workflow_run_replay row for run {run_id:?} vanished after its write"
            ))
        })
    }

    /// The replay binding of `run_id`; miss = `Ok(None)`.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn run_replay_get(
        &self,
        run_id: &str,
    ) -> Result<Option<ReplayBinding>, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                "SELECT hook_seed, definition_hash FROM workflow_run_replay WHERE run_id = ?1",
                [Value::Text(run_id.to_string())],
            )
            .await
            .seal()?;
        match rows.next() {
            Some(row) => Ok(Some(ReplayBinding {
                hook_seed: seed_from_sql(row.get(0).seal()?),
                definition_hash: row.get(1).seal()?,
            })),
            None => Ok(None),
        }
    }
}

fn row_to_gate(row: &Row) -> Result<GateRow, SettingsError> {
    let on_expiry: String = row.get(6).seal()?;
    let status: String = row.get(8).seal()?;
    let answer: Option<String> = row.get(9).seal()?;
    Ok(GateRow {
        open: GateOpen {
            run_id: row.get(0).seal()?,
            step_key: row.get(1).seal()?,
            workflow_id: row.get(2).seal()?,
            recipient: row.get(3).seal()?,
            timeout_ms: row.get(4).seal()?,
            deadline_ms: row.get(5).seal()?,
            on_expiry: serde_json::from_str(&on_expiry)?,
            waiting_event: row.get(7).seal()?,
        },
        status: GateStatus::from_wire(&status)?,
        answer: answer.map(|a| serde_json::from_str(&a)).transpose()?,
        settled_event: row.get(10).seal()?,
        uuid: row.get(11).seal()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EventRow;
    use serde_json::json;

    async fn logged(db: &SettingsDb, id: &str) {
        db.event_append(&EventRow {
            id: id.into(),
            ts_ms: 1,
            scope: "gate".into(),
            run_id: Some("r".into()),
            workflow: None,
            step_key: Some("ask".into()),
            name: "human_gate_waiting".into(),
            payload: json!({}),
            caused_by: None,
        })
        .await
        .expect("append");
    }

    fn open(waiting: &str) -> GateOpen {
        GateOpen {
            run_id: "r".into(),
            step_key: "ask".into(),
            workflow_id: "wf".into(),
            recipient: "dev".into(),
            timeout_ms: 1000,
            deadline_ms: 5000,
            on_expiry: json!("fail"),
            waiting_event: waiting.into(),
        }
    }

    /// A gate survives reopening the file, and settles exactly once.
    #[tokio::test]
    async fn a_gate_survives_reopen_and_settles_exactly_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        {
            let db = SettingsDb::open(&path).await.expect("open");
            logged(&db, "e1").await;
            db.gate_open(&open("e1")).await.expect("gate_open");
        }
        let db = SettingsDb::open(&path).await.expect("reopen");
        let row = db.gate_get("r", "ask").await.expect("get").expect("row");
        assert_eq!(row.open, open("e1"));
        assert_eq!(row.status, GateStatus::Waiting);
        assert_eq!(row.uuid.len(), 36, "every row carries a uuid");
        assert_eq!(
            db.gate_list_waiting(None).await.expect("list").items.len(),
            1
        );

        logged(&db, "e2").await;
        let answer = json!("ship it");
        assert!(
            db.gate_settle("r", "ask", GateStatus::Answered, Some(&answer), "e2")
                .await
                .expect("settle")
        );
        assert!(
            !db.gate_settle("r", "ask", GateStatus::Expired, None, "e2")
                .await
                .expect("second settle"),
            "a settled gate cannot settle again"
        );
        let row = db.gate_get("r", "ask").await.expect("get").expect("row");
        assert_eq!(row.status, GateStatus::Answered);
        assert_eq!(row.answer, Some(answer));
        assert_eq!(row.settled_event.as_deref(), Some("e2"));
        assert!(
            db.gate_list_waiting(None)
                .await
                .expect("list")
                .items
                .is_empty()
        );
    }

    /// A binding survives reopening the file bit-for-bit across the full `u64`
    /// seed range, and an unbound run reads back as none.
    #[tokio::test]
    async fn a_replay_binding_survives_reopen_bit_for_bit() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let binding = ReplayBinding {
            hook_seed: u64::MAX - 6,
            definition_hash: "ab".repeat(32),
        };
        {
            let db = SettingsDb::open(&path).await.expect("open");
            assert_eq!(
                db.run_replay_bind("r", &binding).await.expect("bind"),
                binding
            );
        }
        let db = SettingsDb::open(&path).await.expect("reopen");
        assert_eq!(db.run_replay_get("r").await.expect("get"), Some(binding));
        assert_eq!(
            db.run_replay_get("never-bound").await.expect("get"),
            None,
            "no binding is invented"
        );
    }

    /// A second bind never re-keys the run: the binding on record comes back.
    #[tokio::test]
    async fn a_replay_binding_is_write_once() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let first = ReplayBinding {
            hook_seed: 7,
            definition_hash: "a".repeat(64),
        };
        let second = ReplayBinding {
            hook_seed: 8,
            definition_hash: "b".repeat(64),
        };
        db.run_replay_bind("r", &first).await.expect("first bind");
        assert_eq!(
            db.run_replay_bind("r", &second).await.expect("second bind"),
            first
        );
        assert_eq!(db.run_replay_get("r").await.expect("get"), Some(first));
        assert_eq!(db.run_replay_get("other").await.expect("get"), None);
    }

    /// Re-opening a gate is refused, and a waiting event absent from the log
    /// is refused by the foreign key.
    #[tokio::test]
    async fn reopen_and_unlogged_waiting_event_are_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(db.gate_open(&open("never-logged")).await.is_err());
        logged(&db, "e1").await;
        db.gate_open(&open("e1")).await.expect("first");
        assert!(db.gate_open(&open("e1")).await.is_err());
        assert!(
            db.gate_settle("r", "ask", GateStatus::Waiting, None, "e1")
                .await
                .is_err()
        );
    }
}
