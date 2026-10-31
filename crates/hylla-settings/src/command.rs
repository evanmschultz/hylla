//! Non-launching command continuation. Store ownership never grants process authority.

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::db::TransactionBehavior;
use crate::retry::{begin_with_lock_retry, commit_with_lock_retry};
use crate::{SealDriverError, SettingsDb, SettingsError};

macro_rules! identifier {
    ($name:ident) => {
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);
        impl TryFrom<String> for $name {
            type Error = CommandError;
            fn try_from(value: String) -> Result<Self, Self::Error> {
                if value.trim().is_empty() {
                    return Err(CommandError::InvalidIdentifier);
                }
                Ok(Self(value))
            }
        }
        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0
            }
        }
        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    };
}

identifier!(CommandRequestId);
identifier!(CommandRunId);
identifier!(CommandStepId);
identifier!(CommandAttemptId);
identifier!(CommandControllerId);
identifier!(CommandPrincipal);
identifier!(CommandEventId);

/// Host-authenticated observation of the owned attempt, not a process instruction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandTerminalEvidence {
    pub run_id: CommandRunId,
    pub attempt_id: CommandAttemptId,
    pub controller_id: CommandControllerId,
    pub epoch: i64,
    pub evidence_id: CommandEventId,
    pub outcome: CommandTerminalOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandTerminalOutcome {
    Exited { code: i32 },
    Signalled { signal: i32 },
    OwnedTreeTerminated,
}

/// An upstream SHA-256 digest. The adapter must compute it from admitted bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CommandFingerprint(String);

impl TryFrom<String> for CommandFingerprint {
    type Error = CommandError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.len() != 64
            || !value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(CommandError::InvalidFingerprint);
        }
        Ok(Self(value))
    }
}
impl From<CommandFingerprint> for String {
    fn from(value: CommandFingerprint) -> Self {
        value.0
    }
}

/// Exact admitted inputs, not mutable refs to inputs that will be resolved later.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandBinding {
    pub principal: CommandPrincipal,
    pub definition_id: String,
    pub definition: CommandFingerprint,
    pub fingerprint: CommandFingerprint,
    pub resolved_commit: String,
    pub checkout_identity: String,
    pub tree: CommandFingerprint,
    pub executable_provenance: CommandFingerprint,
    pub env_provenance: CommandFingerprint,
    pub argv: Vec<String>,
    pub input: Json,
    pub deadline_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandAction {
    Accept,
    Observe,
    RecordReceipt,
    MarkUncertain,
    Reattach,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandState {
    Accepted,
    Uncertain { reason: String },
    Completed { receipt: Json },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandContinuation {
    pub request_id: CommandRequestId,
    pub run_id: CommandRunId,
    pub step_id: CommandStepId,
    pub attempt_id: CommandAttemptId,
    pub controller_id: CommandControllerId,
    pub epoch: i64,
    pub binding: CommandBinding,
    pub state: CommandState,
    pub cause: CommandEventId,
}

impl CommandContinuation {
    /// Uncertainty retains the reservation. This is not a process/admission lease.
    pub fn reserved(&self) -> bool {
        !matches!(self.state, CommandState::Completed { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutboxEntry {
    pub id: CommandEventId,
    pub cause: CommandEventId,
    pub continuation: CommandContinuation,
}

#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    #[error("command identifier is blank")]
    InvalidIdentifier,
    #[error("command fingerprint is not lowercase SHA-256 hex")]
    InvalidFingerprint,
    #[error("command admission binding is incomplete")]
    InvalidBinding,
    #[error("command access or current definition refused")]
    Refused,
    #[error("request already exists with different admitted inputs")]
    Conflict,
    #[error("command continuation not found")]
    NotFound,
    #[error("command controller is stale")]
    StaleController,
    #[error("command transition would replay or replace an established result")]
    InvalidTransition,
    #[error("terminal receipt lacks bound, host-authenticated evidence")]
    InvalidTerminalEvidence,
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

/// The host must authenticate the current caller and current definition here,
/// including for duplicates. The callback runs in the transaction, immediately
/// before the protected store action. It must not perform process effects.
/// For terminal receipts the host must authenticate the evidence source, bind
/// its observation to this owned run/attempt/controller, and verify termination
/// of the owned tree before releasing host resources. Typed evidence and database
/// state do not prove OS state. Reject unverifiable observations, including on
/// duplicate receipts. No callback result grants launch/control authority.
impl SettingsDb {
    pub async fn command_accept<G>(
        &self,
        request: CommandRequestId,
        binding: CommandBinding,
        cause: CommandEventId,
        guard: G,
    ) -> Result<CommandContinuation, CommandError>
    where
        G: FnOnce(
                &CommandBinding,
                CommandAction,
                Option<&CommandTerminalEvidence>,
            ) -> Result<(), CommandError>
            + Send
            + 'static,
    {
        if binding.definition_id.trim().is_empty()
            || binding.checkout_identity.trim().is_empty()
            || binding.resolved_commit.trim().is_empty()
            || binding.argv.first().is_none_or(|s| s.is_empty())
            || binding.deadline_ms <= 0
        {
            return Err(CommandError::InvalidBinding);
        }
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                guard(&binding, CommandAction::Accept, None)?;
                if let Some(old) = read(&tx, &request)? {
                    if old.binding != binding {
                        return Err(CommandError::Conflict);
                    }
                    return Ok(old);
                }
                let row = CommandContinuation {
                    request_id: request,
                    run_id: CommandRunId(mint(&tx)?),
                    step_id: CommandStepId(mint(&tx)?),
                    attempt_id: CommandAttemptId(mint(&tx)?),
                    controller_id: CommandControllerId(mint(&tx)?),
                    epoch: 0,
                    binding,
                    state: CommandState::Accepted,
                    cause,
                };
                tx.execute(
                    "INSERT INTO command_continuations (request_id, body) VALUES (?1, ?2)",
                    params![row.request_id.as_str(), serde_json::to_string(&row)?],
                )
                .seal()?;
                append(&tx, &row, &row.cause)?;
                commit_with_lock_retry(tx)?;
                Ok(row)
            })
            .await
    }

    pub async fn command_observe<G>(
        &self,
        request: CommandRequestId,
        guard: G,
    ) -> Result<CommandContinuation, CommandError>
    where
        G: FnOnce(
                &CommandBinding,
                CommandAction,
                Option<&CommandTerminalEvidence>,
            ) -> Result<(), CommandError>
            + Send
            + 'static,
    {
        self.conn()
            .with_conn(move |conn| {
                let row = read(conn, &request)?.ok_or(CommandError::NotFound)?;
                guard(&row.binding, CommandAction::Observe, None)?;
                Ok(row)
            })
            .await
    }

    /// Reattaches observation only. A new epoch fences store writes, not the old
    /// process. The cause is also the stable operation ID: retry it unchanged
    /// after a lost response. Replay requires current rights and a still-current
    /// resulting epoch. There is no start/retry/cancel/control API here.
    pub async fn command_reattach<G>(
        &self,
        request: CommandRequestId,
        controller: CommandControllerId,
        epoch: i64,
        cause: CommandEventId,
        guard: G,
    ) -> Result<CommandContinuation, CommandError>
    where
        G: FnOnce(
                &CommandBinding,
                CommandAction,
                Option<&CommandTerminalEvidence>,
            ) -> Result<(), CommandError>
            + Send
            + 'static,
    {
        self.command_change(
            request,
            (controller, epoch),
            cause,
            CommandAction::Reattach,
            None,
            guard,
        )
        .await
    }

    /// Records an observation, never an instruction to replay uncertain work.
    pub async fn command_record<G>(
        &self,
        request: CommandRequestId,
        controller: CommandControllerId,
        epoch: i64,
        cause: CommandEventId,
        state: CommandState,
        guard: G,
    ) -> Result<CommandContinuation, CommandError>
    where
        G: FnOnce(
                &CommandBinding,
                CommandAction,
                Option<&CommandTerminalEvidence>,
            ) -> Result<(), CommandError>
            + Send
            + 'static,
    {
        let action = match &state {
            CommandState::Accepted => return Err(CommandError::InvalidTransition),
            CommandState::Uncertain { reason } if reason.trim().is_empty() => {
                return Err(CommandError::InvalidTransition);
            }
            CommandState::Uncertain { .. } => CommandAction::MarkUncertain,
            CommandState::Completed { .. } => CommandAction::RecordReceipt,
        };
        self.command_change(
            request,
            (controller, epoch),
            cause,
            action,
            Some(state),
            guard,
        )
        .await
    }

    async fn command_change<G>(
        &self,
        request: CommandRequestId,
        (controller, epoch): (CommandControllerId, i64),
        cause: CommandEventId,
        action: CommandAction,
        state: Option<CommandState>,
        guard: G,
    ) -> Result<CommandContinuation, CommandError>
    where
        G: FnOnce(
                &CommandBinding,
                CommandAction,
                Option<&CommandTerminalEvidence>,
            ) -> Result<(), CommandError>
            + Send
            + 'static,
    {
        self.conn().with_conn(move |conn| {
            let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
            let mut row = read(&tx, &request)?.ok_or(CommandError::NotFound)?;
            let evidence = match &state {
                Some(CommandState::Completed { receipt }) => Some(serde_json::from_value::<CommandTerminalEvidence>(receipt.clone())
                    .map_err(|_| CommandError::InvalidTerminalEvidence)?),
                _ => None,
            };
            guard(&row.binding, action, evidence.as_ref())?;
            if action == CommandAction::Reattach {
                let replay: Option<(String, i64, String)> = tx.query_row(
                    "SELECT controller_id, epoch, body FROM command_reattach_operations WHERE request_id = ?1 AND operation_id = ?2",
                    params![request.as_str(), cause.as_str()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().seal()?;
                if let Some((original_controller, original_epoch, body)) = replay {
                    if original_controller != controller.as_str() || original_epoch != epoch { return Err(CommandError::Conflict); }
                    let result: CommandContinuation = serde_json::from_str(&body)?;
                    if row.controller_id != result.controller_id || row.epoch != result.epoch { return Err(CommandError::StaleController); }
                    return Ok(row);
                }
            }
            if row.controller_id != controller || row.epoch != epoch { return Err(CommandError::StaleController); }
            if let Some(evidence) = evidence
                && (evidence.run_id != row.run_id || evidence.attempt_id != row.attempt_id
                    || evidence.controller_id != controller || evidence.epoch != epoch
                    || matches!(evidence.outcome, CommandTerminalOutcome::Signalled { signal } if signal <= 0)) {
                return Err(CommandError::InvalidTerminalEvidence);
            }
            if let Some(state) = state {
                if row.state == state { return Ok(row); }
                if matches!(row.state, CommandState::Completed { .. }) { return Err(CommandError::InvalidTransition); }
                row.state = state;
            } else {
                row.controller_id = CommandControllerId(mint(&tx)?);
                row.epoch = row.epoch.checked_add(1).ok_or(CommandError::InvalidTransition)?;
            }
            tx.execute("UPDATE command_continuations SET body = ?2 WHERE request_id = ?1",
                params![request.as_str(), serde_json::to_string(&row)?]).seal()?;
            append(&tx, &row, &cause)?;
            if action == CommandAction::Reattach {
                tx.execute("INSERT INTO command_reattach_operations (request_id, operation_id, controller_id, epoch, body) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![request.as_str(), cause.as_str(), controller.as_str(), epoch, serde_json::to_string(&row)?]).seal()?;
            }
            commit_with_lock_retry(tx)?;
            Ok(row)
        }).await
    }

    /// Fully drained durable observations for an authorized request. Consumers
    /// project by stable event ID; this does not acknowledge cross-store audit.
    pub async fn command_outbox<G>(
        &self,
        request: CommandRequestId,
        guard: G,
    ) -> Result<Vec<CommandOutboxEntry>, CommandError>
    where
        G: FnOnce(
                &CommandBinding,
                CommandAction,
                Option<&CommandTerminalEvidence>,
            ) -> Result<(), CommandError>
            + Send
            + 'static,
    {
        self.conn().with_conn(move |conn| {
            let row = read(conn, &request)?.ok_or(CommandError::NotFound)?;
            guard(&row.binding, CommandAction::Observe, None)?;
            let mut stmt = conn.prepare("SELECT uuid, cause, body FROM command_outbox WHERE request_id = ?1 ORDER BY rowid").seal()?;
            let mut cursor = stmt.query([request.as_str()]).seal()?;
            let mut result = Vec::new();
            while let Some(row) = cursor.next().seal()? {
                result.push(CommandOutboxEntry {
                    id: CommandEventId(row.get(0).seal()?), cause: CommandEventId(row.get(1).seal()?),
                    continuation: serde_json::from_str(&row.get::<_, String>(2).seal()?)?,
                });
            }
            Ok(result)
        }).await
    }
}

fn read(
    conn: &rusqlite::Connection,
    request: &CommandRequestId,
) -> Result<Option<CommandContinuation>, CommandError> {
    let body: Option<String> = conn
        .query_row(
            "SELECT body FROM command_continuations WHERE request_id = ?1",
            [request.as_str()],
            |r| r.get(0),
        )
        .optional()
        .seal()?;
    body.map(|s| serde_json::from_str(&s).map_err(CommandError::from))
        .transpose()
}

fn mint(conn: &rusqlite::Connection) -> Result<String, CommandError> {
    conn.query_row(
        &format!("SELECT {}", crate::migrate::command_uuid_sql()),
        [],
        |r| r.get(0),
    )
    .seal()
    .map_err(CommandError::from)
}

fn append(
    tx: &rusqlite::Transaction<'_>,
    row: &CommandContinuation,
    cause: &CommandEventId,
) -> Result<(), CommandError> {
    tx.execute(
        "INSERT INTO command_outbox (request_id, cause, body) VALUES (?1, ?2, ?3)",
        params![
            row.request_id.as_str(),
            cause.as_str(),
            serde_json::to_string(row)?
        ],
    )
    .seal()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> CommandRequestId {
        "request".to_owned().try_into().unwrap()
    }
    fn cause() -> CommandEventId {
        "cause".to_owned().try_into().unwrap()
    }
    fn binding() -> CommandBinding {
        let hash: CommandFingerprint = "a".repeat(64).try_into().unwrap();
        CommandBinding {
            principal: "owner".to_owned().try_into().unwrap(),
            definition_id: "declared".into(),
            definition: hash.clone(),
            fingerprint: hash.clone(),
            resolved_commit: "fixed-commit".into(),
            checkout_identity: "owned-checkout".into(),
            tree: hash.clone(),
            executable_provenance: hash.clone(),
            env_provenance: hash,
            argv: vec!["cargo".into(), "literal;$(not-a-shell)".into()],
            input: Json::Null,
            deadline_ms: 100,
        }
    }
    fn allow(
        _: &CommandBinding,
        _: CommandAction,
        _: Option<&CommandTerminalEvidence>,
    ) -> Result<(), CommandError> {
        Ok(())
    }
    fn deny(
        _: &CommandBinding,
        _: CommandAction,
        _: Option<&CommandTerminalEvidence>,
    ) -> Result<(), CommandError> {
        Err(CommandError::Refused)
    }
    fn terminal(row: &CommandContinuation) -> CommandState {
        CommandState::Completed {
            receipt: serde_json::to_value(CommandTerminalEvidence {
                run_id: row.run_id.clone(),
                attempt_id: row.attempt_id.clone(),
                controller_id: row.controller_id.clone(),
                epoch: row.epoch,
                evidence_id: "owned-host-observation".to_owned().try_into().unwrap(),
                outcome: CommandTerminalOutcome::Exited { code: 0 },
            })
            .unwrap(),
        }
    }

    #[tokio::test]
    async fn command_retry_new_cause_preserves_acceptance() {
        let db = SettingsDb::open_in_memory().await.unwrap();
        let first = db
            .command_accept(request(), binding(), cause(), allow)
            .await
            .unwrap();
        let retry_cause = "retry-envelope".to_owned().try_into().unwrap();
        assert_eq!(
            db.command_accept(request(), binding(), retry_cause, allow)
                .await
                .unwrap(),
            first
        );
        let events = db.command_outbox(request(), allow).await.unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].cause, first.cause);
    }

    #[tokio::test]
    async fn command_reattach_lost_reply_is_durable() {
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).unwrap();
        let db = SettingsDb::open(&path).await.unwrap();
        let first = db
            .command_accept(request(), binding(), cause(), allow)
            .await
            .unwrap();
        let next = db
            .command_reattach(request(), first.controller_id.clone(), 0, cause(), allow)
            .await
            .unwrap();
        drop(db);
        let db = SettingsDb::open(&path).await.unwrap();
        assert_eq!(
            db.command_reattach(request(), first.controller_id.clone(), 0, cause(), allow)
                .await
                .unwrap(),
            next
        );
        assert!(matches!(
            db.command_reattach(request(), first.controller_id.clone(), 0, cause(), deny)
                .await,
            Err(CommandError::Refused)
        ));
        let different = "different-operation".to_owned().try_into().unwrap();
        assert!(matches!(
            db.command_reattach(request(), first.controller_id, 0, different, allow)
                .await,
            Err(CommandError::StaleController)
        ));
        assert_eq!(db.command_outbox(request(), allow).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn command_reattach_replay_returns_current_completed_row_after_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).unwrap();
        let db = SettingsDb::open(&path).await.unwrap();
        let first = db
            .command_accept(request(), binding(), cause(), allow)
            .await
            .unwrap();
        let next = db
            .command_reattach(
                request(),
                first.controller_id.clone(),
                first.epoch,
                cause(),
                allow,
            )
            .await
            .unwrap();
        let completed = db
            .command_record(
                request(),
                next.controller_id.clone(),
                next.epoch,
                "completion".to_owned().try_into().unwrap(),
                terminal(&next),
                allow,
            )
            .await
            .unwrap();
        let events = db.command_outbox(request(), allow).await.unwrap();
        assert_eq!(events.len(), 3);
        drop(db);
        let db = SettingsDb::open(&path).await.unwrap();
        assert_eq!(
            db.command_observe(request(), allow).await.unwrap(),
            completed
        );
        let replay = db
            .command_reattach(
                request(),
                first.controller_id.clone(),
                first.epoch,
                cause(),
                allow,
            )
            .await
            .unwrap();
        assert_eq!(replay, completed);
        assert!(!replay.reserved());
        let replay_events = db.command_outbox(request(), allow).await.unwrap();
        assert_eq!(replay_events.len(), events.len());
        for (actual, expected) in replay_events.iter().zip(&events) {
            assert_eq!(actual.id, expected.id);
            assert_eq!(actual.cause, expected.cause);
            assert_eq!(actual.continuation, expected.continuation);
        }
        for (controller, epoch) in [
            (next.controller_id.clone(), first.epoch),
            (first.controller_id.clone(), next.epoch),
        ] {
            assert!(matches!(
                db.command_reattach(request(), controller, epoch, cause(), allow)
                    .await,
                Err(CommandError::Conflict)
            ));
        }
        let latest = db
            .command_reattach(
                request(),
                next.controller_id,
                next.epoch,
                "second-reattach".to_owned().try_into().unwrap(),
                allow,
            )
            .await
            .unwrap();
        assert!(matches!(
            db.command_reattach(request(), first.controller_id, first.epoch, cause(), allow)
                .await,
            Err(CommandError::StaleController)
        ));
        assert_eq!(db.command_observe(request(), allow).await.unwrap(), latest);
        assert_eq!(db.command_outbox(request(), allow).await.unwrap().len(), 4);
    }

    #[tokio::test]
    async fn command_empty_terminal_evidence_keeps_uncertainty() {
        let db = SettingsDb::open_in_memory().await.unwrap();
        let first = db
            .command_accept(request(), binding(), cause(), allow)
            .await
            .unwrap();
        let uncertain = db
            .command_record(
                request(),
                first.controller_id.clone(),
                0,
                cause(),
                CommandState::Uncertain {
                    reason: "host lost".into(),
                },
                allow,
            )
            .await
            .unwrap();
        for receipt in [
            Json::Null,
            serde_json::json!({}),
            serde_json::json!({"exit": 0}),
        ] {
            assert!(
                db.command_record(
                    request(),
                    first.controller_id.clone(),
                    0,
                    cause(),
                    CommandState::Completed { receipt },
                    allow
                )
                .await
                .is_err()
            );
            assert_eq!(
                db.command_observe(request(), allow).await.unwrap(),
                uncertain
            );
        }
        assert_eq!(db.command_outbox(request(), allow).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn command_terminal_evidence_needs_host_authentication_and_exact_binding() {
        let db = SettingsDb::open_in_memory().await.unwrap();
        let first = db
            .command_accept(request(), binding(), cause(), allow)
            .await
            .unwrap();
        let uncertain = db
            .command_record(
                request(),
                first.controller_id.clone(),
                0,
                cause(),
                CommandState::Uncertain {
                    reason: "disconnected".into(),
                },
                allow,
            )
            .await
            .unwrap();
        let receipt = terminal(&first);
        assert!(matches!(
            db.command_record(
                request(),
                first.controller_id.clone(),
                0,
                cause(),
                receipt.clone(),
                |_, action, evidence| {
                    assert_eq!(action, CommandAction::RecordReceipt);
                    assert!(evidence.is_some());
                    Err(CommandError::Refused)
                }
            )
            .await,
            Err(CommandError::Refused)
        ));
        assert_eq!(
            db.command_observe(request(), allow).await.unwrap(),
            uncertain
        );
        let mut wrong = first.clone();
        wrong.attempt_id = "foreign-attempt".to_owned().try_into().unwrap();
        assert!(matches!(
            db.command_record(
                request(),
                first.controller_id.clone(),
                0,
                cause(),
                terminal(&wrong),
                allow
            )
            .await,
            Err(CommandError::InvalidTerminalEvidence)
        ));
        let completed = db
            .command_record(
                request(),
                first.controller_id.clone(),
                0,
                cause(),
                receipt.clone(),
                |_, _, evidence| {
                    assert_eq!(
                        evidence.unwrap().evidence_id.as_str(),
                        "owned-host-observation"
                    );
                    Ok(())
                },
            )
            .await
            .unwrap();
        assert!(!completed.reserved());
        assert!(matches!(
            db.command_record(request(), first.controller_id, 0, cause(), receipt, deny)
                .await,
            Err(CommandError::Refused)
        ));
        assert_eq!(db.command_outbox(request(), allow).await.unwrap().len(), 3);
    }

    #[tokio::test]
    async fn command_duplicate_conflict_and_current_rights() {
        let db = SettingsDb::open_in_memory().await.unwrap();
        assert!(matches!(
            db.command_accept(request(), binding(), cause(), deny).await,
            Err(CommandError::Refused)
        ));
        let first = db
            .command_accept(request(), binding(), cause(), allow)
            .await
            .unwrap();
        assert_eq!(
            db.command_accept(request(), binding(), cause(), allow)
                .await
                .unwrap(),
            first
        );
        assert!(matches!(
            db.command_accept(request(), binding(), cause(), deny).await,
            Err(CommandError::Refused)
        ));
        assert!(matches!(
            db.command_observe(request(), deny).await,
            Err(CommandError::Refused)
        ));
        let mut changed = binding();
        changed.argv.push("different".into());
        assert!(matches!(
            db.command_accept(request(), changed, cause(), allow).await,
            Err(CommandError::Conflict)
        ));
        assert_eq!(db.command_outbox(request(), allow).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn command_receipt_lost_reply_reopen_and_no_replay() {
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).unwrap();
        let db = SettingsDb::open(&path).await.unwrap();
        let first = db
            .command_accept(request(), binding(), cause(), allow)
            .await
            .unwrap();
        let result = terminal(&first);
        let completed = db
            .command_record(
                request(),
                first.controller_id.clone(),
                0,
                cause(),
                result.clone(),
                allow,
            )
            .await
            .unwrap();
        drop(db);
        let db = SettingsDb::open(&path).await.unwrap();
        assert_eq!(
            db.command_accept(request(), binding(), cause(), allow)
                .await
                .unwrap(),
            completed
        );
        assert_eq!(
            db.command_record(
                request(),
                first.controller_id.clone(),
                0,
                cause(),
                result,
                allow
            )
            .await
            .unwrap(),
            completed
        );
        assert!(matches!(
            db.command_record(
                request(),
                first.controller_id,
                0,
                cause(),
                CommandState::Uncertain {
                    reason: "unknown".into()
                },
                allow
            )
            .await,
            Err(CommandError::InvalidTransition)
        ));
        assert_eq!(db.command_outbox(request(), allow).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn command_uncertainty_reserved_and_takeover_fences_only_store() {
        let db = SettingsDb::open_in_memory().await.unwrap();
        let first = db
            .command_accept(request(), binding(), cause(), allow)
            .await
            .unwrap();
        let uncertain = db
            .command_record(
                request(),
                first.controller_id.clone(),
                0,
                cause(),
                CommandState::Uncertain {
                    reason: "lost supervisor".into(),
                },
                allow,
            )
            .await
            .unwrap();
        assert!(uncertain.reserved());
        assert_eq!(
            db.command_accept(request(), binding(), cause(), allow)
                .await
                .unwrap(),
            uncertain
        );
        assert!(matches!(
            db.command_reattach(request(), first.controller_id.clone(), 0, cause(), deny)
                .await,
            Err(CommandError::Refused)
        ));
        let next = db
            .command_reattach(request(), first.controller_id.clone(), 0, cause(), allow)
            .await
            .unwrap();
        assert_eq!(next.state, uncertain.state);
        assert_eq!(next.attempt_id, first.attempt_id);
        assert_eq!(next.binding.deadline_ms, first.binding.deadline_ms);
        assert_ne!(next.controller_id, first.controller_id);
        assert_eq!(next.epoch, 1);
        assert!(next.reserved());
        assert!(matches!(
            db.command_record(
                request(),
                first.controller_id.clone(),
                0,
                cause(),
                terminal(&first),
                allow
            )
            .await,
            Err(CommandError::StaleController)
        ));
        assert!(matches!(
            db.command_record(
                request(),
                next.controller_id,
                1,
                cause(),
                CommandState::Accepted,
                allow
            )
            .await,
            Err(CommandError::InvalidTransition)
        ));
    }

    #[tokio::test]
    async fn command_real_connections_concurrent_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).unwrap();
        let left = SettingsDb::open(&path).await.unwrap();
        let right = SettingsDb::open(&path).await.unwrap();
        let (a, b) = tokio::join!(
            left.command_accept(request(), binding(), cause(), allow),
            right.command_accept(request(), binding(), cause(), allow)
        );
        assert_eq!(a.unwrap(), b.unwrap());
        assert_eq!(
            left.command_outbox(request(), allow).await.unwrap().len(),
            1
        );
        let another = left
            .command_accept(
                "other".to_owned().try_into().unwrap(),
                binding(),
                cause(),
                allow,
            )
            .await
            .unwrap();
        let first = right.command_observe(request(), allow).await.unwrap();
        assert_ne!(first.run_id, another.run_id);
        assert_ne!(first.attempt_id, another.attempt_id);
    }

    #[tokio::test]
    async fn command_outbox_failure_rolls_back_accept_and_transition() {
        let db = SettingsDb::open_in_memory().await.unwrap();
        db.conn().execute_batch("CREATE TRIGGER refuse_command_outbox BEFORE INSERT ON command_outbox BEGIN SELECT RAISE(ABORT, 'outbox unavailable'); END;").await.unwrap();
        assert!(
            db.command_accept(request(), binding(), cause(), allow)
                .await
                .is_err()
        );
        assert!(matches!(
            db.command_observe(request(), allow).await,
            Err(CommandError::NotFound)
        ));
        db.conn()
            .execute_batch("DROP TRIGGER refuse_command_outbox;")
            .await
            .unwrap();
        let first = db
            .command_accept(request(), binding(), cause(), allow)
            .await
            .unwrap();
        db.conn().execute_batch("CREATE TRIGGER refuse_command_outbox BEFORE INSERT ON command_outbox BEGIN SELECT RAISE(ABORT, 'outbox unavailable'); END;").await.unwrap();
        assert!(
            db.command_record(
                request(),
                first.controller_id.clone(),
                0,
                cause(),
                terminal(&first),
                allow
            )
            .await
            .is_err()
        );
        assert_eq!(db.command_observe(request(), allow).await.unwrap(), first);
        assert_eq!(db.command_outbox(request(), allow).await.unwrap().len(), 1);
    }
}
