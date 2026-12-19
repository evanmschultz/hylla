//! The `agent_records` repo: one stored row per agent Hylla starts.
//!
//! Storage only. Nothing here starts, opens, addresses or ends an agent, a
//! process or a terminal.
//!
//! - A row is keyed by the agent's short id ([`crate::ShortId`]). Every id
//!   ever given is also kept in `agent_short_ids_given`, which is never
//!   deleted from, so a removed failed start does not free its id.
//! - Commit before publication: the caller uses a short id outside the
//!   database only after [`crate::SettingsDb::agent_record_save`] has
//!   committed. No process is started, addressed or audited under an id whose
//!   save has not committed. This is the caller's contract; this module
//!   cannot enforce it.
//! - The short id selects one attempt because it is never given twice. It
//!   does not authenticate the caller.
//! - `holds_name` guards the name index and the terminal index together: two
//!   rows with `holds_name = 1` never share a name, and never share a
//!   terminal. A row holds its name while it is starting, living or lost. A save
//!   is refused too when such a row holds another spelling of its name, as
//!   the stored aliases give it.
//! - Every write is one statement that carries the state it expects in its
//!   `WHERE` clause, inside one immediate transaction. A write that finds
//!   another state is refused with the state it found, and changes nothing.
//!   One write is not refused: a take-over's end of the record that held the
//!   name. One that finds another state changes nothing, and its save then
//!   meets the name as a plain save does. Nor is the end of the holder of a
//!   terminal that ended: it is found by its terminal, and a terminal no
//!   eligible agent holds changes nothing. Nor is a launch's
//!   end of its own record that its terminal's end ended first: it writes only
//!   how the program ended.
//! - Two processes on one machine that open the same database file are
//!   covered by the write lock and the unique indexes. Two machines are out
//!   of scope.
//! - A row names the host process that saved it. A starting or living row whose host is
//!   proven gone is marked lost by [`crate::SettingsDb::agent_records_lost_pass`]; only its
//!   state changes.
//! - A launch taking a name from a proven-gone holder ends that record and saves
//!   its own in one transaction: [`crate::SettingsDb::agent_record_save_taking_over`].

use std::collections::BTreeSet;

use camino::Utf8PathBuf;
use time::{OffsetDateTime, UtcOffset};

use crate::agent_hosts::{AgentHostMark, HostLockIdentity, is_boot_id, is_host_id};
use crate::board_names::alias_names_in;
use crate::db::{Query, Row, Transaction, TransactionBehavior, Value};
use crate::retry::{begin_with_lock_retry, commit_with_lock_retry};
use crate::util::{self, Listing, list_drained};
use crate::{KeptCall, SealDriverError, SettingsDb, SettingsError, ShortId};

/// SQLite's primary result code for a constraint a row broke.
const SQLITE_CONSTRAINT: i32 = 19;

/// Where a started agent stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentState {
    /// Saved, and its start has not finished. It holds its name and terminal.
    Starting,
    /// Started. It holds its name and terminal.
    Living,
    /// Ended. Its name and terminal are free; its short id stays given.
    Ended,
    /// The host process that saved the record is gone. The agent's process may still run.
    /// The record keeps its name and terminal, because, in the developer's words, "after a
    /// crash or a system restart, agents are picked up from that and started again by the
    /// launcher". One write moves a lost record on: a launch that takes over its name ends it,
    /// when the holder is proven gone, as
    /// [`crate::SettingsDb::agent_record_save_taking_over`] says.
    Lost,
}

impl AgentState {
    /// On-disk word.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            AgentState::Starting => "starting",
            AgentState::Living => "living",
            AgentState::Ended => "ended",
            AgentState::Lost => "lost",
        }
    }

    /// Parses the stored word, failing with its own error on any other. The
    /// word is left out of the error, and is never read as ended.
    pub(crate) fn parse(raw: &str, short_id: &str) -> Result<Self, SettingsError> {
        match raw {
            "starting" => Ok(AgentState::Starting),
            "living" => Ok(AgentState::Living),
            "ended" => Ok(AgentState::Ended),
            "lost" => Ok(AgentState::Lost),
            _ => Err(SettingsError::UnknownAgentState {
                short_id: short_id.to_owned(),
            }),
        }
    }
}

/// How an agent's program ended, as its record keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentExit {
    /// It exited with this code.
    Exited(i32),
    /// A signal of this number ended it.
    Signalled(i32),
    /// Not known: the agent has not ended, its end was not read, the end was written by a
    /// path that does not see the program, or the record was ended before records kept it.
    #[default]
    Unknown,
}

impl AgentExit {
    /// The stored `exit_code` and `exit_signal` cells.
    fn cells(self) -> (Value, Value) {
        match self {
            AgentExit::Exited(code) => (Value::Integer(i64::from(code)), Value::Null),
            AgentExit::Signalled(signal) => (Value::Null, Value::Integer(i64::from(signal))),
            AgentExit::Unknown => (Value::Null, Value::Null),
        }
    }

    /// Reads the stored cells back: at most one is set, and each fits an `i32`. Only the
    /// column and the short id are named otherwise.
    fn read(code: Option<i64>, signal: Option<i64>, short_id: &str) -> Result<Self, SettingsError> {
        let corrupt = |what: &str| {
            SettingsError::CorruptRow(format!("agent_records.{what} for agent {short_id:?}"))
        };
        let narrow = |raw: i64, column: &str| {
            i32::try_from(raw).map_err(|_| corrupt(&format!("{column} is out of range")))
        };
        match (code, signal) {
            (None, None) => Ok(AgentExit::Unknown),
            (Some(code), None) => Ok(AgentExit::Exited(narrow(code, "exit_code")?)),
            (None, Some(signal)) => Ok(AgentExit::Signalled(narrow(signal, "exit_signal")?)),
            (Some(_), Some(_)) => Err(corrupt("exit_code and exit_signal are both set")),
        }
    }
}

/// What a save records for a new agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAgentRecord {
    /// The agent's short id. It must never have been given before.
    pub short_id: ShortId,
    /// The agent's readable name. Not empty, and held by no starting,
    /// living or lost agent.
    pub name: String,
    /// The id of a stored agent type.
    pub type_id: String,
    /// The core's session string for the agent's terminal; `None` for an
    /// agent with no terminal. When given: not empty, and held by no starting,
    /// living or lost agent.
    pub terminal: Option<String>,
    /// The folder the agent starts in: an absolute path.
    pub start_folder: Utf8PathBuf,
    /// Whether Hylla made the start folder.
    pub hylla_made_start_folder: bool,
    /// The folder the agent works in, when it has one: an absolute path.
    pub working_folder: Option<Utf8PathBuf>,
    /// When the agent was started. Stored in UTC.
    pub started_at: OffsetDateTime,
    /// The host process that saves the record, as [`crate::AgentHost::mark`] gives it;
    /// `None` for a record no host claims, which the lost pass never marks.
    pub host: Option<AgentHostMark>,
}

/// One stored agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRecord {
    /// What the save recorded.
    pub agent: NewAgentRecord,
    /// Where the agent stands.
    pub state: AgentState,
    /// When the agent ended, once it has.
    pub ended_at: Option<OffsetDateTime>,
    /// Whether the agent holds its name and its terminal.
    pub holds_name: bool,
    /// How the agent's program ended, as the end that marked the record saw it. `hylla launch`
    /// waits on the program and keeps its own code or signal. The end of the agent's terminal
    /// sees only the shell: it keeps the signal that ended the shell, which took the program
    /// with it, or [`AgentExit::Unknown`] when the shell exited by itself; never a code. When
    /// both end it, the launch's exit wins over the terminal's. An end a take-over finds has no
    /// waiter on the program and leaves it [`AgentExit::Unknown`].
    pub exit: AgentExit,
}

/// The `SELECT` column list, in the order
/// [`crate::agent_records::row_to_agent_record`] reads.
const COLUMNS: &str = "short_id, name, type_id, terminal, start_folder, \
     hylla_made_start_folder, working_folder, started_at, state, ended_at, holds_name, host, \
     host_lock, host_boot, exit_code, exit_signal";

/// Binds the short id as `?1`.
const GIVE_ID_SQL: &str = "INSERT INTO agent_short_ids_given (short_id) VALUES (?1)";

/// Binds [`crate::NewAgentRecord`] as `?1..?8`, the starting state as `?9`, and the
/// host's id, lock identity and boot id as `?10`, `?11` and `?12`. The caller appends
/// `RETURNING`
/// [`crate::agent_records::COLUMNS`].
const INSERT_SQL: &str = "INSERT INTO agent_records (
        short_id, name, type_id, terminal, start_folder, hylla_made_start_folder,
        working_folder, started_at, state, ended_at, holds_name, host, host_lock, host_boot
     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, 1, ?10, ?11, ?12)";

impl SettingsDb {
    /// Records a new agent in the state [`crate::AgentState::Starting`], holding its
    /// name and terminal, and marks its short id as given.
    ///
    /// Every check runs before any write, in one immediate transaction.
    ///
    /// # Errors
    /// [`crate::SettingsError::InvalidAgentRecord`] for an empty name or terminal, a
    /// start or working folder that is not an absolute path, a host id no claim gives, or a
    /// type id no stored type has; [`crate::SettingsError::AgentRecordTaken`] for a short id
    /// given before, a terminal a starting, living or lost agent holds, or a name one
    /// holds under any spelling of it; [`crate::SettingsError::CorruptRow`] for
    /// an aliases row that does not parse; timestamp, contention or driver
    /// failures. A refusal writes nothing: neither the row nor the id.
    pub async fn agent_record_save(
        &self,
        agent: &NewAgentRecord,
    ) -> Result<AgentRecord, SettingsError> {
        check_new(agent)?;
        let started_at = utc_rfc3339(agent.started_at)?;
        let agent = agent.clone();
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                let written = save_in(&tx, &agent, started_at)?;
                commit_with_lock_retry(tx)?;
                Ok(written)
            })
            .await
    }

    /// Binds a saved starting record to the host that will run it. Never replaces a claim.
    ///
    /// # Errors
    /// Returns an error when the record is absent, no longer starting or already claimed,
    /// when the host cannot supply a lock identity, or when the store write fails.
    pub async fn agent_record_bind_host(
        &self,
        short_id: &ShortId,
        host: &crate::AgentHost,
    ) -> Result<(), SettingsError> {
        let mark = host.mark().ok_or(SettingsError::InvalidAgentRecord {
            field: "host",
            reason: "no lock identity",
        })?;
        let sql = "UPDATE agent_records SET host = ?2, host_lock = ?3, host_boot = ?4 \
                   WHERE short_id = ?1 AND state = ?5 AND holds_name = 1 \
                   AND host IS NULL AND host_lock IS NULL AND host_boot IS NULL RETURNING short_id";
        let params = vec![
            Value::Text(short_id.as_str().to_owned()),
            Value::Text(mark.id),
            Value::Text(mark.lock.to_string()),
            mark.boot.map_or(Value::Null, Value::Text),
            Value::Text(AgentState::Starting.as_str().to_owned()),
        ];
        self.agent_record_guarded(short_id, sql.to_owned(), params, "bound to a host", |_| {
            Ok(())
        })
        .await
    }

    /// Releases a failed saved start only while no host has claimed it. A concurrent winner
    /// keeps its starting record, name and terminal.
    ///
    /// # Errors
    /// Returns a store error if the guarded write cannot complete.
    pub async fn agent_record_remove_unclaimed_start(
        &self,
        id: &ShortId,
    ) -> Result<bool, SettingsError> {
        let sql = "DELETE FROM agent_records WHERE short_id = ?1 AND state = ?2 AND holds_name = 1 \
                   AND host IS NULL AND host_lock IS NULL AND host_boot IS NULL RETURNING short_id";
        let params = vec![
            Value::Text(id.as_str().to_owned()),
            Value::Text(AgentState::Starting.as_str().to_owned()),
        ];
        match self
            .agent_record_guarded(
                id,
                sql.to_owned(),
                params,
                "removed as an unclaimed start",
                |_| Ok(()),
            )
            .await
        {
            Ok(()) => Ok(true),
            Err(
                SettingsError::AgentRecordNotFound { .. } | SettingsError::AgentStateRefused { .. },
            ) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Marks a starting agent living.
    ///
    /// # Errors
    /// [`crate::SettingsError::AgentRecordNotFound`] when no agent has `short_id`;
    /// [`crate::SettingsError::AgentStateRefused`] with the state found when the
    /// agent is not starting; [`crate::SettingsError::UnknownAgentState`] when the
    /// stored state is an unknown word; contention or driver failures.
    pub async fn agent_record_mark_living(
        &self,
        short_id: &ShortId,
    ) -> Result<AgentRecord, SettingsError> {
        self.agent_record_bind_child(short_id, None).await
    }

    /// Marks a starting record living and binds the observed child identity in the same write.
    /// A missing observation does not confer legacy status.
    ///
    /// # Errors
    /// As for [`Self::agent_record_mark_living`].
    pub async fn agent_record_bind_child(
        &self,
        short_id: &ShortId,
        child: Option<(i64, i64)>,
    ) -> Result<AgentRecord, SettingsError> {
        let sql = format!(
            "UPDATE agent_records SET state = ?2, agent_pid = ?4, agent_start_time = ?5 WHERE short_id = ?1 AND state = ?3 \
             RETURNING {COLUMNS}"
        );
        let params = vec![
            Value::Text(short_id.as_str().to_owned()),
            Value::Text(AgentState::Living.as_str().to_owned()),
            Value::Text(AgentState::Starting.as_str().to_owned()),
            child.map_or(Value::Null, |(pid, _)| Value::Integer(pid)),
            child.map_or(Value::Null, |(_, start)| Value::Integer(start)),
        ];
        self.agent_record_guarded(short_id, sql, params, "marked living", row_to_agent_record)
            .await
    }

    /// Marks a living agent ended at `at`, its end unknown, and frees its name and terminal.
    /// Only the state, `ended_at`, `holds_name` and the exit change.
    ///
    /// # Errors
    /// [`crate::SettingsError::AgentRecordNotFound`] when no agent has `short_id`;
    /// [`crate::SettingsError::AgentStateRefused`] with the state found when the
    /// agent is not living (a starting agent is removed, not ended, and a lost one is left
    /// as it is);
    /// [`crate::SettingsError::UnknownAgentState`] when the stored state is an
    /// unknown word; timestamp, contention or driver failures.
    pub async fn agent_record_mark_ended(
        &self,
        short_id: &ShortId,
        at: OffsetDateTime,
    ) -> Result<AgentRecord, SettingsError> {
        self.mark_ended(short_id, at, AgentExit::Unknown, false)
            .await
    }

    /// Marks a living agent ended at `at`, its program having ended as `exit`, and frees its
    /// name and terminal, as [`Self::agent_record_mark_ended`] does.
    ///
    /// The waiter on the program sees its real end, so that end wins over the end of its
    /// terminal, which sees only the shell: an agent already ended that holds no name takes
    /// `exit` and keeps its first end time, and the write passes. An unknown `exit` adds
    /// nothing and leaves that record's exit as it is. A record is never brought back, and a
    /// record that holds a name is never ended here unless it is living.
    ///
    /// # Errors
    /// As [`Self::agent_record_mark_ended`], with an ended agent not refused.
    pub async fn agent_record_mark_ended_as(
        &self,
        short_id: &ShortId,
        at: OffsetDateTime,
        exit: AgentExit,
    ) -> Result<AgentRecord, SettingsError> {
        self.mark_ended(short_id, at, exit, true).await
    }

    /// The one write of both ends. `found_ended` lets an ended record that holds no name take a
    /// known `exit`; the state, `ended_at` and `holds_name` of such a record stay as they are.
    async fn mark_ended(
        &self,
        short_id: &ShortId,
        at: OffsetDateTime,
        exit: AgentExit,
        found_ended: bool,
    ) -> Result<AgentRecord, SettingsError> {
        // SQLite reads every `state` in `SET` as the row stood before the write.
        let sql = format!(
            "UPDATE agent_records SET state = ?2, \
             ended_at = CASE WHEN state = ?4 THEN ?3 ELSE ended_at END, holds_name = 0, \
             exit_code = CASE WHEN state = ?4 OR ?7 THEN ?5 ELSE exit_code END, \
             exit_signal = CASE WHEN state = ?4 OR ?7 THEN ?6 ELSE exit_signal END \
             WHERE short_id = ?1 AND (state = ?4 OR (?8 AND state = ?2 AND holds_name = 0)) \
             RETURNING {COLUMNS}"
        );
        let (exit_code, exit_signal) = exit.cells();
        let params = vec![
            Value::Text(short_id.as_str().to_owned()),
            Value::Text(AgentState::Ended.as_str().to_owned()),
            Value::Text(utc_rfc3339(at)?),
            Value::Text(AgentState::Living.as_str().to_owned()),
            exit_code,
            exit_signal,
            Value::Integer(i64::from(exit != AgentExit::Unknown)),
            Value::Integer(i64::from(found_ended)),
        ];
        self.agent_record_guarded(short_id, sql, params, "marked ended", row_to_agent_record)
            .await
    }

    /// Marks ended at `at` the living or lost agent that holds `terminal`,
    /// because that terminal has ended as `exit`, and frees its name and
    /// terminal. Only the state, `ended_at`, `holds_name` and the exit change.
    /// An unclaimed start is taken back instead: it never ran, so it leaves no ended
    /// record for a board step. Returns `Ok(None)` for that or no eligible holder.
    ///
    /// A starting agent is left to its launcher once it has a host. Before then an
    /// observed exit races the host bind: only one can move the unclaimed record.
    ///
    /// A plain read looks for the holder first, so the end of a terminal no
    /// agent holds, as most tabs are, takes no write lock.
    ///
    /// # Errors
    /// [`crate::SettingsError::UnknownAgentState`] when the ended row reads
    /// back with an unknown state word, which cannot pass the write; timestamp,
    /// contention or driver failures. An error writes nothing.
    pub async fn agent_record_end_holding_terminal(
        &self,
        terminal: &str,
        at: OffsetDateTime,
        exit: AgentExit,
    ) -> Result<Option<AgentRecord>, SettingsError> {
        self.end_terminal_after_read(terminal, at, exit, || async {})
            .await
    }

    async fn end_terminal_after_read<F: std::future::Future<Output = ()>>(
        &self,
        terminal: &str,
        at: OffsetDateTime,
        exit: AgentExit,
        after_read: impl FnOnce() -> F,
    ) -> Result<Option<AgentRecord>, SettingsError> {
        // Repeat the entire eligibility check in the write. A bind between the read and
        // write must protect a starting record, and a replacement must never inherit an exit.
        const OPEN: &str = "terminal = ?1 AND holds_name = 1";
        const UNCLAIMED: &str = "state = 'starting' AND host IS NULL AND host_lock IS NULL AND host_boot IS NULL AND agent_pid IS NULL AND agent_start_time IS NULL";
        const RAN: &str = "state IN ('living', 'lost')";
        let mut held = self
            .conn()
            .query(
                &format!("SELECT short_id, state FROM agent_records WHERE {OPEN} AND ({RAN} OR ({UNCLAIMED})) LIMIT 1"),
                [Value::Text(terminal.to_owned())],
            )
            .await
            .seal()?;
        let Some(row) = held.next() else {
            return Ok(None);
        };
        let short_id: String = row.get(0).seal()?;
        let state: String = row.get(1).seal()?;
        after_read().await;
        if state == AgentState::Starting.as_str() {
            // Never fall through to a living end if the launcher won the bind.
            let sql =
                format!("DELETE FROM agent_records WHERE {OPEN} AND short_id = ?2 AND {UNCLAIMED}");
            let params = [Value::Text(terminal.to_owned()), Value::Text(short_id)];
            return self
                .conn()
                .with_conn(move |conn| {
                    let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                    tx.run(&sql, params).seal()?;
                    commit_with_lock_retry(tx)?;
                    Ok(None)
                })
                .await;
        }
        let sql = format!(
            "UPDATE agent_records SET state = ?2, ended_at = ?3, holds_name = 0, \
             exit_code = ?4, exit_signal = ?5 \
             WHERE {OPEN} AND {RAN} AND short_id = ?6 RETURNING {COLUMNS}"
        );
        let (exit_code, exit_signal) = exit.cells();
        let params = vec![
            Value::Text(terminal.to_owned()),
            Value::Text(AgentState::Ended.as_str().to_owned()),
            Value::Text(utc_rfc3339(at)?),
            exit_code,
            exit_signal,
            Value::Text(short_id),
        ];
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                let mut rows = tx.query(&sql, params).seal()?;
                // The terminal index lets at most one holder have it.
                let ended = rows
                    .next()
                    .map(|row| row_to_agent_record(&row))
                    .transpose()?;
                commit_with_lock_retry(tx)?;
                Ok(ended)
            })
            .await
    }

    /// Removes the record of a start that did not finish. Its short id stays
    /// given.
    ///
    /// # Errors
    /// [`crate::SettingsError::AgentRecordNotFound`] when no agent has `short_id`;
    /// [`crate::SettingsError::AgentStateRefused`] with the state found when the
    /// agent is not starting (a lost one included), and the row is unchanged;
    /// [`crate::SettingsError::UnknownAgentState`] when the stored state is an
    /// unknown word; contention or driver failures.
    pub async fn agent_record_remove_failed_start(
        &self,
        short_id: &ShortId,
    ) -> Result<(), SettingsError> {
        let sql = "DELETE FROM agent_records WHERE short_id = ?1 AND state = ?2 RETURNING short_id"
            .to_owned();
        let params = vec![
            Value::Text(short_id.as_str().to_owned()),
            Value::Text(AgentState::Starting.as_str().to_owned()),
        ];
        self.agent_record_guarded(short_id, sql, params, "removed as a failed start", |_| {
            Ok(())
        })
        .await
    }

    /// Saves `kept`, the call a launch of the starting agent `short_id` asked for and the
    /// layout its place changes counted against, on its record, so a later start of the same
    /// agent asks the same. An empty call clears it.
    ///
    /// # Errors
    /// [`crate::SettingsError::AgentRecordNotFound`] when no agent has `short_id`;
    /// [`crate::SettingsError::AgentStateRefused`] with the state found when the agent is not
    /// starting, and the row is unchanged; contention or driver failures.
    pub async fn agent_record_set_launch_call(
        &self,
        short_id: &ShortId,
        kept: &KeptCall,
    ) -> Result<(), SettingsError> {
        let stored = if kept.call.is_empty() {
            Value::Null
        } else {
            Value::Text(serde_json::to_string(kept)?)
        };
        self.agent_record_put_launch_call(short_id, stored).await
    }

    /// Stores `text` as it stands as the launch call of the starting agent `short_id`, so a
    /// test can hold a call this build does not read.
    ///
    /// # Errors
    /// As [`Self::agent_record_set_launch_call`].
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub async fn agent_record_set_launch_call_text(
        &self,
        short_id: &ShortId,
        text: &str,
    ) -> Result<(), SettingsError> {
        self.agent_record_put_launch_call(short_id, Value::Text(text.to_owned()))
            .await
    }

    /// Stores `word` as it stands as the state of the agent `short_id`, so another crate's
    /// test can hold a record whose state this build does not read.
    ///
    /// # Errors
    /// [`crate::SettingsError::AgentRecordNotFound`] when no agent has `short_id`; contention
    /// or driver failures.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub async fn agent_record_set_state_text(
        &self,
        short_id: &ShortId,
        word: &str,
    ) -> Result<(), SettingsError> {
        let sql =
            "UPDATE agent_records SET state = ?2 WHERE short_id = ?1 RETURNING short_id".to_owned();
        let params = vec![
            Value::Text(short_id.as_str().to_owned()),
            Value::Text(word.to_owned()),
        ];
        self.agent_record_guarded(short_id, sql, params, "given a state word", |_| Ok(()))
            .await
    }

    /// Writes `stored` into the launch call of the starting agent `short_id`.
    async fn agent_record_put_launch_call(
        &self,
        short_id: &ShortId,
        stored: Value,
    ) -> Result<(), SettingsError> {
        let sql = "UPDATE agent_records SET launch_call = ?3 WHERE short_id = ?1 AND state = ?2 \
                   RETURNING short_id"
            .to_owned();
        let params = vec![
            Value::Text(short_id.as_str().to_owned()),
            Value::Text(AgentState::Starting.as_str().to_owned()),
            stored,
        ];
        self.agent_record_guarded(short_id, sql, params, "given its launch call", |_| Ok(()))
            .await
    }

    /// The call the launch of the agent `short_id` asked for, as its record keeps it, with its
    /// layout; an empty call when it asked for nothing of its own, or when no agent has
    /// `short_id`.
    ///
    /// # Errors
    /// [`crate::SettingsError::CorruptRow`] for a stored call that does not read, its text not
    /// shown; driver failures.
    pub async fn agent_record_launch_call(
        &self,
        short_id: &ShortId,
    ) -> Result<KeptCall, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                "SELECT launch_call FROM agent_records WHERE short_id = ?1",
                [Value::Text(short_id.as_str().to_owned())],
            )
            .await
            .seal()?;
        let Some(row) = rows.next() else {
            return Ok(KeptCall::default());
        };
        let stored: Option<String> = row.get(0).seal()?;
        let Some(stored) = stored else {
            return Ok(KeptCall::default());
        };
        serde_json::from_str(&stored).map_err(|e| {
            SettingsError::CorruptRow(format!(
                "agent_records.launch_call of agent {:?} does not read: {:?} error at line {}, \
                 column {}",
                short_id.as_str(),
                e.classify(),
                e.line(),
                e.column()
            ))
        })
    }

    /// The agent with `short_id`; a miss is `Ok(None)`.
    ///
    /// # Errors
    /// [`crate::SettingsError::UnknownAgentState`] for an unknown state word;
    /// reconstruction or driver failures.
    pub async fn agent_record_get(
        &self,
        short_id: &ShortId,
    ) -> Result<Option<AgentRecord>, SettingsError> {
        self.agent_record_where("short_id = ?1", short_id.as_str())
            .await
    }

    /// The starting, living or lost agent that holds `name`; `Ok(None)` when none
    /// does. The record's state says which.
    ///
    /// # Errors
    /// As [`crate::SettingsDb::agent_record_get`].
    pub async fn agent_record_holding_name(
        &self,
        name: &str,
    ) -> Result<Option<AgentRecord>, SettingsError> {
        self.agent_record_where("name = ?1 AND holds_name = 1", name)
            .await
    }

    /// The starting, living or lost agent that holds `terminal`; `Ok(None)` when
    /// none does.
    ///
    /// # Errors
    /// As [`crate::SettingsDb::agent_record_get`].
    pub async fn agent_record_holding_terminal(
        &self,
        terminal: &str,
    ) -> Result<Option<AgentRecord>, SettingsError> {
        self.agent_record_where("terminal = ?1 AND holds_name = 1", terminal)
            .await
    }

    /// The ended agent whose record held `terminal` and was ended at or after `since`: of
    /// several, the one ended last. `Ok(None)` when none was. It only reads.
    ///
    /// The end times are compared after the read, on the parsed times: their stored text is not
    /// ordered.
    ///
    /// # Errors
    /// As [`crate::SettingsDb::agent_record_get`].
    pub async fn agent_record_ended_on_terminal_since(
        &self,
        terminal: &str,
        since: OffsetDateTime,
    ) -> Result<Option<AgentRecord>, SettingsError> {
        let ended = util::list_drained_params(
            self.conn(),
            &format!(
                "SELECT {COLUMNS} FROM agent_records \
                 WHERE terminal = ?1 AND state = ?2 AND holds_name = 0 ORDER BY short_id"
            ),
            vec![
                Value::Text(terminal.to_owned()),
                Value::Text(AgentState::Ended.as_str().to_owned()),
            ],
            None,
            row_to_agent_record,
        )
        .await?;
        Ok(ended
            .items
            .into_iter()
            .filter(|record| record.ended_at.is_some_and(|at| at >= since))
            .max_by_key(|record| record.ended_at))
    }

    /// An agent other than `not` whose name is one of `names`, the spellings of one name, and
    /// whose record started after `after`, in any state: of several, the one started first.
    /// `Ok(None)` when none did. It only reads.
    ///
    /// The start times are compared after the read, on the parsed times: their stored text is
    /// not ordered.
    ///
    /// # Errors
    /// As [`crate::SettingsDb::agent_record_get`].
    pub async fn agent_record_namesake_started_after(
        &self,
        names: &[String],
        not: &ShortId,
        after: OffsetDateTime,
    ) -> Result<Option<AgentRecord>, SettingsError> {
        if names.is_empty() {
            return Ok(None);
        }
        let slots = (2..=names.len() + 1)
            .map(|at| format!("?{at}"))
            .collect::<Vec<_>>()
            .join(", ");
        let params = std::iter::once(Value::Text(not.as_str().to_owned()))
            .chain(names.iter().map(|name| Value::Text(name.clone())))
            .collect();
        let named = util::list_drained_params(
            self.conn(),
            &format!(
                "SELECT {COLUMNS} FROM agent_records \
                 WHERE short_id != ?1 AND name IN ({slots}) ORDER BY short_id"
            ),
            params,
            None,
            row_to_agent_record,
        )
        .await?;
        Ok(named
            .items
            .into_iter()
            .filter(|record| record.agent.started_at > after)
            .min_by_key(|record| record.agent.started_at))
    }

    /// Lists every agent: those that hold their name first, then by start
    /// time and short id. Drained, or truncated and reported.
    ///
    /// The order is made after the read, on the parsed start times: their
    /// stored text is not ordered. Every row is read even under a limit, so a
    /// limit keeps the first rows of this order.
    ///
    /// # Errors
    /// Contention past the budget, [`crate::SettingsError::UnknownAgentState`],
    /// reconstruction, or driver failures.
    pub async fn agent_record_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<AgentRecord>, SettingsError> {
        let mut items = list_drained(
            self.conn(),
            &format!("SELECT {COLUMNS} FROM agent_records ORDER BY short_id"),
            None,
            row_to_agent_record,
        )
        .await?
        .items;
        items.sort_by(|a, b| {
            b.holds_name
                .cmp(&a.holds_name)
                .then(a.agent.started_at.cmp(&b.agent.started_at))
                .then_with(|| a.agent.short_id.cmp(&b.agent.short_id))
        });
        let truncated = limit.is_some_and(|n| items.len() > n);
        if let Some(n) = limit {
            items.truncate(n);
        }
        Ok(Listing { items, truncated })
    }

    /// Living agents with a terminal in this boot, keyed by the record, not the reusable name.
    /// `None` means the current boot could not be read.
    ///
    /// # Errors
    /// Contention, an invalid short id or a driver failure.
    pub async fn living_terminals(&self) -> Result<Option<Vec<(ShortId, String)>>, SettingsError> {
        use crate::agent_hosts::{SystemBoot, boot_now};
        match boot_now(&SystemBoot) {
            Some(boot) => self.living_terminals_in_boot(&boot).await.map(Some),
            None => Ok(None),
        }
    }

    async fn living_terminals_in_boot(
        &self,
        boot: &str,
    ) -> Result<Vec<(ShortId, String)>, SettingsError> {
        let listing = util::list_drained_params(
            self.conn(),
            "SELECT short_id, name FROM agent_records WHERE state = 'living' \
             AND terminal IS NOT NULL AND host_boot = ?1 ORDER BY name",
            vec![Value::Text(boot.to_owned())],
            None,
            |row| {
                let id: String = row.get(0).seal()?;
                Ok((parse_short_id(&id, "agent_records")?, row.get(1).seal()?))
            },
        )
        .await?;
        Ok(listing.items)
    }

    /// The spawned program's PID and kernel start time, if captured for this record.
    ///
    /// # Errors
    /// Returns a storage error when the record cannot be read.
    pub async fn agent_child_identity(
        &self,
        id: &ShortId,
    ) -> Result<Option<(i64, i64)>, SettingsError> {
        let mut rows = self.conn().query("SELECT agent_pid, agent_start_time FROM agent_records WHERE short_id=?1 AND agent_pid IS NOT NULL", [id.as_str()]).await.seal()?;
        rows.next()
            .map(|row| Ok((row.get(0).seal()?, row.get(1).seal()?)))
            .transpose()
    }

    /// The names starting, living and lost agents hold, in the form
    /// [`crate::readable_name`] takes.
    ///
    /// # Errors
    /// [`crate::SettingsError::UnknownAgentState`] when a holder's stored state
    /// is an unknown word; contention past the budget or driver failures.
    pub async fn agent_held_names(&self) -> Result<BTreeSet<String>, SettingsError> {
        let listing = list_drained(
            self.conn(),
            "SELECT name, state, short_id FROM agent_records WHERE holds_name = 1 ORDER BY name",
            None,
            |row| {
                let name: String = row.get(0).seal()?;
                let state: String = row.get(1).seal()?;
                let short_id: String = row.get(2).seal()?;
                AgentState::parse(&state, &short_id)?;
                Ok(name)
            },
        )
        .await?;
        Ok(listing.items.into_iter().collect())
    }

    /// Every short id ever given, also those of ended agents and removed
    /// failed starts, in the form [`crate::short_id`] takes.
    ///
    /// # Errors
    /// [`crate::SettingsError::CorruptRow`] for a stored id that does not parse;
    /// contention past the budget or driver failures.
    pub async fn agent_short_ids_given(&self) -> Result<BTreeSet<ShortId>, SettingsError> {
        let listing = list_drained(
            self.conn(),
            "SELECT short_id FROM agent_short_ids_given ORDER BY short_id",
            None,
            |row| parse_short_id(&row.get::<String>(0).seal()?, "agent_short_ids_given"),
        )
        .await?;
        Ok(listing.items.into_iter().collect())
    }

    /// The first agent whose row matches `predicate` on `?1`.
    async fn agent_record_where(
        &self,
        predicate: &'static str,
        value: &str,
    ) -> Result<Option<AgentRecord>, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                &format!("SELECT {COLUMNS} FROM agent_records WHERE {predicate}"),
                [Value::Text(value.to_owned())],
            )
            .await
            .seal()?;
        rows.next().map(|row| row_to_agent_record(&row)).transpose()
    }

    /// Runs one write that names the state it expects in its `WHERE` clause
    /// and returns a row when it changed one. When it changed none, the
    /// state found in the same transaction is the refusal.
    async fn agent_record_guarded<T, F>(
        &self,
        short_id: &ShortId,
        sql: String,
        params: Vec<Value>,
        action: &'static str,
        read: F,
    ) -> Result<T, SettingsError>
    where
        T: Send + 'static,
        F: FnOnce(&Row) -> Result<T, SettingsError> + Send + 'static,
    {
        let short_id = short_id.as_str().to_owned();
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                let mut rows = tx.query(&sql, params).seal()?;
                let Some(row) = rows.next() else {
                    let refusal = match state_of(&tx, &short_id)? {
                        None => SettingsError::AgentRecordNotFound { short_id },
                        Some(found) => SettingsError::AgentStateRefused {
                            short_id,
                            action,
                            found,
                        },
                    };
                    return Err(refusal);
                };
                let written = read(&row)?;
                commit_with_lock_retry(tx)?;
                Ok(written)
            })
            .await
    }
}

/// Saves `agent` as starting inside the writer's transaction `tx`, every check before the
/// write, and answers the row as written. `started_at` is its start time as stored.
pub(crate) fn save_in(
    tx: &Transaction,
    agent: &NewAgentRecord,
    started_at: String,
) -> Result<AgentRecord, SettingsError> {
    if let Some(refusal) = first_clash(tx, agent)? {
        return Err(refusal);
    }
    if !agent_type_stored(tx, &agent.type_id)? {
        return Err(SettingsError::InvalidAgentRecord {
            field: "type_id",
            reason: "names no stored agent type",
        });
    }
    let mut rows = insert_or_refuse(tx, agent, started_at)?;
    let Some(row) = rows.next() else {
        return Err(SettingsError::CorruptRow(
            "agent_records insert returned no row".to_owned(),
        ));
    };
    row_to_agent_record(&row)
}

/// Refuses an empty name or terminal and a folder that is not absolute,
/// before any transaction opens.
pub(crate) fn check_new(agent: &NewAgentRecord) -> Result<(), SettingsError> {
    let invalid = |field: &'static str, reason: &'static str| -> Result<(), SettingsError> {
        Err(SettingsError::InvalidAgentRecord { field, reason })
    };
    if agent.name.trim().is_empty() {
        return invalid("name", "empty");
    }
    if agent
        .terminal
        .as_deref()
        .is_some_and(|terminal| terminal.trim().is_empty())
    {
        return invalid("terminal", "empty");
    }
    if !agent.start_folder.is_absolute() {
        return invalid("start_folder", "not an absolute path");
    }
    if agent
        .working_folder
        .as_ref()
        .is_some_and(|folder| !folder.is_absolute())
    {
        return invalid("working_folder", "not an absolute path");
    }
    if agent
        .host
        .as_ref()
        .is_some_and(|host| !is_host_id(&host.id))
    {
        return invalid("host", "not a host id");
    }
    if agent
        .host
        .as_ref()
        .and_then(|host| host.boot.as_deref())
        .is_some_and(|boot| !is_boot_id(boot))
    {
        return invalid("host", "not a boot id");
    }
    Ok(())
}

/// The first of the short id, the name and the terminal that is already
/// taken, read in the writer's transaction. The name is taken when a
/// starting, living or lost agent holds it under any spelling the stored
/// aliases give it.
fn first_clash(
    tx: &Transaction,
    agent: &NewAgentRecord,
) -> Result<Option<SettingsError>, SettingsError> {
    let taken = |field: &'static str, value: &str| {
        Some(SettingsError::AgentRecordTaken {
            field,
            value: value.to_owned(),
        })
    };
    let short_id = agent.short_id.as_str();
    if any_row(
        tx,
        "SELECT 1 FROM agent_short_ids_given WHERE short_id = ?1 \
         UNION ALL SELECT 1 FROM agent_records WHERE short_id = ?1",
        short_id,
    )? {
        return Ok(taken("short_id", short_id));
    }
    let holds = "SELECT 1 FROM agent_records WHERE name = ?1 AND holds_name = 1";
    if any_row(tx, holds, &agent.name)? {
        return Ok(taken("name", &agent.name));
    }
    // A message to any spelling of a session reaches one holder, so a record under another
    // spelling holds this name too.
    for spelling in alias_names_in(tx)?.all_names_of(&agent.name) {
        if spelling != agent.name && any_row(tx, holds, &spelling)? {
            return Ok(taken("name", &agent.name));
        }
    }
    if let Some(terminal) = &agent.terminal
        && any_row(
            tx,
            "SELECT 1 FROM agent_records WHERE terminal = ?1 AND holds_name = 1",
            terminal,
        )?
    {
        return Ok(taken("terminal", terminal));
    }
    Ok(None)
}

/// Whether a stored agent type has the id `type_id`.
fn agent_type_stored(tx: &Transaction, type_id: &str) -> Result<bool, SettingsError> {
    any_row(tx, "SELECT 1 FROM agent_types WHERE uuid = ?1", type_id)
}

/// Whether `sql`, with `value` bound as `?1`, returns a row.
fn any_row(tx: &Transaction, sql: &str, value: &str) -> Result<bool, SettingsError> {
    Ok(tx
        .query(sql, [Value::Text(value.to_owned())])
        .seal()?
        .next()
        .is_some())
}

/// Inserts the row and gives its short id, returning the row as written.
///
/// The unique indexes are the last guard if these checks and the indexes
/// ever disagree, for example under a writer that skips the checks. A
/// constraint refusal that [`crate::agent_records::first_clash`] explains
/// becomes the same typed refusal the checks give; any other passes through.
fn insert_or_refuse(
    tx: &Transaction,
    agent: &NewAgentRecord,
    started_at: String,
) -> Result<crate::db::Rows, SettingsError> {
    match insert_new(tx, agent, started_at) {
        Err(error) if is_constraint(&error) => Err(first_clash(tx, agent)?.unwrap_or(error)),
        written => written,
    }
}

/// Inserts the row, then gives its short id. The row goes first, so a
/// constraint the row breaks leaves no given id for the clash check to find.
fn insert_new(
    tx: &Transaction,
    agent: &NewAgentRecord,
    started_at: String,
) -> Result<crate::db::Rows, SettingsError> {
    let params = vec![
        Value::Text(agent.short_id.as_str().to_owned()),
        Value::Text(agent.name.clone()),
        Value::Text(agent.type_id.clone()),
        agent.terminal.clone().map_or(Value::Null, Value::Text),
        Value::Text(agent.start_folder.as_str().to_owned()),
        Value::Integer(i64::from(agent.hylla_made_start_folder)),
        agent.working_folder.as_ref().map_or(Value::Null, |folder| {
            Value::Text(folder.as_str().to_owned())
        }),
        Value::Text(started_at),
        Value::Text(AgentState::Starting.as_str().to_owned()),
        agent
            .host
            .as_ref()
            .map_or(Value::Null, |host| Value::Text(host.id.clone())),
        agent
            .host
            .as_ref()
            .map_or(Value::Null, |host| Value::Text(host.lock.to_string())),
        agent
            .host
            .as_ref()
            .and_then(|host| host.boot.clone())
            .map_or(Value::Null, Value::Text),
    ];
    let rows = tx
        .query(&format!("{INSERT_SQL} RETURNING {COLUMNS}"), params)
        .seal()?;
    tx.run(
        GIVE_ID_SQL,
        [Value::Text(agent.short_id.as_str().to_owned())],
    )
    .seal()?;
    Ok(rows)
}

/// Whether `error` is SQLite refusing a row for a constraint it broke.
fn is_constraint(error: &SettingsError) -> bool {
    matches!(error, SettingsError::Backend(backend)
        if backend.code().map(|code| code.primary) == Some(SQLITE_CONSTRAINT))
}

/// The stored state of the agent with `short_id`, read in the writer's
/// transaction; `None` when no agent has it.
fn state_of(tx: &Transaction, short_id: &str) -> Result<Option<AgentState>, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT state FROM agent_records WHERE short_id = ?1",
            [Value::Text(short_id.to_owned())],
        )
        .seal()?;
    match rows.next() {
        Some(row) => Ok(Some(AgentState::parse(
            &row.get::<String>(0).seal()?,
            short_id,
        )?)),
        None => Ok(None),
    }
}

/// `at` in UTC, in the RFC 3339 form every time column holds. The text is not
/// ordered (the formatter cuts trailing zeros from a fraction of a second), so
/// a stored time is parsed before it is compared.
pub(crate) fn utc_rfc3339(at: OffsetDateTime) -> Result<String, SettingsError> {
    util::format_rfc3339(at.to_offset(UtcOffset::UTC))
}

/// Reads a stored short id back. The text is left out of the error.
pub(crate) fn parse_short_id(raw: &str, table: &str) -> Result<ShortId, SettingsError> {
    ShortId::parse(raw).map_err(|_| {
        SettingsError::CorruptRow(format!("{table}.short_id holds a malformed short id"))
    })
}

/// Reads a stored 0 or 1, naming only the column and the short id otherwise.
fn flag(raw: i64, column: &str, short_id: &str) -> Result<bool, SettingsError> {
    match raw {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(SettingsError::CorruptRow(format!(
            "agent_records.{column} is not 0 or 1 for agent {short_id:?}"
        ))),
    }
}

/// Reconstructs an [`crate::AgentRecord`] from a
/// [`crate::agent_records::COLUMNS`]-shaped row.
fn row_to_agent_record(row: &Row) -> Result<AgentRecord, SettingsError> {
    let short_id = parse_short_id(&row.get::<String>(0).seal()?, "agent_records")?;
    let name: String = row.get(1).seal()?;
    let type_id: String = row.get(2).seal()?;
    let terminal: Option<String> = row.get(3).seal()?;
    let start_folder: String = row.get(4).seal()?;
    let made: i64 = row.get(5).seal()?;
    let working_folder: Option<String> = row.get(6).seal()?;
    let started_at: String = row.get(7).seal()?;
    let state: String = row.get(8).seal()?;
    let ended_at: Option<String> = row.get(9).seal()?;
    let holds_name: i64 = row.get(10).seal()?;
    let host: Option<String> = row.get(11).seal()?;
    let host_lock: Option<String> = row.get(12).seal()?;
    let host_boot: Option<String> = row.get(13).seal()?;
    let exit_code: Option<i64> = row.get(14).seal()?;
    let exit_signal: Option<i64> = row.get(15).seal()?;
    let id = short_id.as_str().to_owned();
    let host = host_of(host, host_lock.as_deref(), host_boot, &id)?;
    Ok(AgentRecord {
        state: AgentState::parse(&state, &id)?,
        ended_at: ended_at.as_deref().map(util::parse_rfc3339).transpose()?,
        holds_name: flag(holds_name, "holds_name", &id)?,
        exit: AgentExit::read(exit_code, exit_signal, &id)?,
        agent: NewAgentRecord {
            hylla_made_start_folder: flag(made, "hylla_made_start_folder", &id)?,
            started_at: util::parse_rfc3339(&started_at)?,
            start_folder: Utf8PathBuf::from(start_folder),
            working_folder: working_folder.map(Utf8PathBuf::from),
            short_id,
            name,
            type_id,
            terminal,
            host,
        },
    })
}

/// Reads a stored host back: the host and its lock identity both or neither, the identity as
/// `<dev>:<ino>`, and a boot id only beside a host. The text is left out of the error.
fn host_of(
    host: Option<String>,
    host_lock: Option<&str>,
    host_boot: Option<String>,
    short_id: &str,
) -> Result<Option<AgentHostMark>, SettingsError> {
    let corrupt = |what: &str| {
        SettingsError::CorruptRow(format!("agent_records.host {what} for agent {short_id:?}"))
    };
    match (host, host_lock) {
        (None, None) if host_boot.is_some() => Err(corrupt("is empty beside a boot id")),
        (None, None) => Ok(None),
        (Some(id), Some(lock)) => {
            let lock = HostLockIdentity::parse(lock)
                .ok_or_else(|| corrupt("has a lock identity that does not parse"))?;
            Ok(Some(AgentHostMark {
                id,
                lock,
                boot: host_boot,
            }))
        }
        _ => Err(corrupt("and host_lock are not both set or both empty")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AgentTypeDeclaration, AgentTypeFreshOrKept, NamingRule, WhenCutOff, readable_name,
        short_id as draw_short_id,
    };

    /// A database with one stored agent type, and that type's id.
    async fn db_with_type() -> (SettingsDb, String) {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let declared = AgentTypeDeclaration {
            name: "builder".to_owned(),
            constitutions: Vec::new(),
            lagom_limit: "builder".to_owned(),
            profile: String::new(),
            prompt_parts: Vec::new(),
            skills: Vec::new(),
            naming_rule: "{type}-{n}".to_owned(),
            start_folder_rule: "a fresh folder".to_owned(),
            working_folder_rule: "a lent checkout".to_owned(),
            when_cut_off: WhenCutOff::Offer,
            fresh_or_kept: AgentTypeFreshOrKept::FollowBoard,
            model: String::new(),
        };
        let created = db
            .agent_type_upsert(None, &declared.stated())
            .await
            .expect("a stored type");
        (db, created.id)
    }

    fn id(raw: &str) -> ShortId {
        ShortId::parse(raw).expect("a short id")
    }

    fn at(seconds: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(seconds).expect("a time")
    }

    /// A new agent whose every field holds a distinct value.
    fn new_agent(short_id: &str, name: &str, type_id: &str, terminal: &str) -> NewAgentRecord {
        NewAgentRecord {
            short_id: id(short_id),
            name: name.to_owned(),
            type_id: type_id.to_owned(),
            terminal: Some(terminal.to_owned()),
            start_folder: Utf8PathBuf::from(format!("/agents/{short_id}")),
            hylla_made_start_folder: true,
            working_folder: Some(Utf8PathBuf::from(format!("/lanes/{short_id}"))),
            started_at: at(1_800_000_000),
            host: None,
        }
    }

    /// Every row of `sql`, every column as stored.
    async fn rows_of(db: &SettingsDb, sql: &str) -> Vec<Vec<Value>> {
        db.conn()
            .query(sql, ())
            .await
            .expect("read")
            .map(|row| {
                (0..row.column_count())
                    .map(|index| row.get::<Value>(index).expect("cell"))
                    .collect()
            })
            .collect()
    }

    /// Both tables, every row and column, to show a refusal wrote nothing.
    async fn both_tables(db: &SettingsDb) -> (Vec<Vec<Value>>, Vec<Vec<Value>>) {
        (
            rows_of(db, "SELECT * FROM agent_records ORDER BY short_id").await,
            rows_of(db, "SELECT * FROM agent_short_ids_given ORDER BY short_id").await,
        )
    }

    fn assert_taken(err: &SettingsError, want: &str) {
        assert!(
            matches!(err, SettingsError::AgentRecordTaken { field, .. } if *field == want),
            "{err:?}"
        );
        assert!(err.is_declaration_refusal(), "{err:?}");
    }

    fn assert_state_refused(err: &SettingsError, want: AgentState) {
        assert!(
            matches!(err, SettingsError::AgentStateRefused { found, .. } if *found == want),
            "{err:?}"
        );
        assert!(!err.is_declaration_refusal(), "{err:?}");
    }

    #[tokio::test]
    async fn board_watch_reads_only_living_terminals_in_the_given_boot() {
        let (db, type_id) = db_with_type().await;
        for (id, boot, terminal, living) in [
            ("aaaaaa", "now", true, true),
            ("bbbbbb", "old", true, true),
            ("cccccc", "now", false, true),
            ("dddddd", "now", true, false),
        ] {
            let mut agent = new_agent(id, id, &type_id, id);
            agent.terminal = terminal.then(|| id.to_owned());
            agent.host = Some(AgentHostMark {
                id: "123-456-0".to_owned(),
                lock: HostLockIdentity { dev: 7, ino: 42 },
                boot: Some(boot.to_owned()),
            });
            db.agent_record_save(&agent).await.expect("save");
            if living {
                db.agent_record_mark_living(&agent.short_id)
                    .await
                    .expect("living");
            }
        }
        assert_eq!(
            db.living_terminals_in_boot("now").await.expect("read"),
            [(id("aaaaaa"), "aaaaaa".to_owned())]
        );
        db.agent_record_mark_ended(&id("aaaaaa"), at(1_800_000_010))
            .await
            .expect("end");
        assert!(
            db.living_terminals_in_boot("now")
                .await
                .expect("read")
                .is_empty()
        );
    }

    /// A saved agent reads back with every field, starting and holding its
    /// name, by each read; one with no terminal and no working folder too.
    #[tokio::test]
    async fn agent_record_a_saved_agent_reads_back_with_every_field() {
        let (db, type_id) = db_with_type().await;
        let full = new_agent("abcdef", "builder-1", &type_id, "term-1");
        let saved = db.agent_record_save(&full).await.expect("save");
        assert_eq!(
            saved,
            AgentRecord {
                agent: full.clone(),
                state: AgentState::Starting,
                ended_at: None,
                holds_name: true,
                exit: AgentExit::Unknown,
            }
        );
        assert_eq!(
            db.agent_record_get(&full.short_id).await.expect("get"),
            Some(saved.clone())
        );
        assert_eq!(
            db.agent_record_holding_name("builder-1")
                .await
                .expect("by name"),
            Some(saved.clone())
        );
        assert_eq!(
            db.agent_record_holding_terminal("term-1")
                .await
                .expect("by terminal"),
            Some(saved.clone())
        );

        let mut bare = new_agent("bcdefg", "builder-2", &type_id, "unused");
        bare.terminal = None;
        bare.working_folder = None;
        bare.hylla_made_start_folder = false;
        let saved_bare = db.agent_record_save(&bare).await.expect("save bare");
        assert_eq!(saved_bare.agent, bare);
        assert_eq!(
            db.agent_record_get(&bare.short_id).await.expect("get"),
            Some(saved_bare.clone())
        );
        let listed = db.agent_record_list(None).await.expect("list");
        assert_eq!(listed.items, vec![saved, saved_bare]);
        assert!(!listed.truncated);
        assert_eq!(
            db.agent_record_get(&id("zzzzzz")).await.expect("miss"),
            None
        );
    }

    /// A starting record keeps the launch call saved on it, with its layout, and gives it back
    /// whole; an empty call clears it; a record that is no longer starting refuses a new call
    /// and keeps its own; an unknown short id gives an empty call.
    ///
    /// Red: in `agent_record_set_launch_call`, drop `AND state = ?2` from the update, and the
    /// living record takes the new call.
    #[tokio::test]
    async fn agent_record_keeps_the_launch_call_of_a_starting_record() {
        use crate::{CallLayout, LaunchCall, PlaceStamp};
        let (db, type_id) = db_with_type().await;
        let agent = new_agent("abcdef", "builder-1", &type_id, "term-1");
        db.agent_record_save(&agent).await.expect("save");
        let (store, short_id) = (&db, &agent.short_id);
        let read = move || async move {
            store
                .agent_record_launch_call(short_id)
                .await
                .expect("read")
        };
        assert_eq!(read().await, KeptCall::default());
        let kept = KeptCall {
            call: LaunchCall {
                profile: Some("codex".to_owned()),
                model: Some("claude-opus-5-5".to_owned()),
                uses: vec!["2=claude-model".to_owned()],
                ..LaunchCall::default()
            },
            layout: Some(CallLayout(vec![PlaceStamp {
                component: "claude-program".to_owned(),
                updated_at: "2026-01-01T00:00:00Z".to_owned(),
            }])),
        };
        db.agent_record_set_launch_call(&agent.short_id, &kept)
            .await
            .expect("a starting record takes its call");
        assert_eq!(read().await, kept);
        db.agent_record_set_launch_call(&agent.short_id, &KeptCall::default())
            .await
            .expect("an empty call clears it");
        assert_eq!(read().await, KeptCall::default());
        db.agent_record_set_launch_call(&agent.short_id, &kept)
            .await
            .expect("saved again");
        db.agent_record_mark_living(&agent.short_id)
            .await
            .expect("living");
        let other = KeptCall {
            call: LaunchCall {
                model: Some("other".to_owned()),
                ..LaunchCall::default()
            },
            layout: None,
        };
        let refused = db
            .agent_record_set_launch_call(&agent.short_id, &other)
            .await
            .expect_err("a living record keeps its call");
        assert_state_refused(&refused, AgentState::Living);
        assert_eq!(read().await, kept);
        assert_eq!(
            db.agent_record_launch_call(&id("zzzzzz"))
                .await
                .expect("a miss"),
            KeptCall::default()
        );
    }

    /// A stored call this build does not read, such as one with a field a later build added,
    /// is a corrupt row that shows none of the stored text.
    ///
    /// Red: in `KeptCall`, drop `#[serde(deny_unknown_fields)]`, and the call reads as empty.
    #[tokio::test]
    async fn agent_record_a_launch_call_this_build_cannot_read_is_a_corrupt_row() {
        let (db, type_id) = db_with_type().await;
        let agent = new_agent("abcdef", "builder-1", &type_id, "term-1");
        db.agent_record_save(&agent).await.expect("save");
        db.agent_record_set_launch_call_text(
            &agent.short_id,
            r#"{"call":{},"from_a_later_build":"hidden-word"}"#,
        )
        .await
        .expect("the text is stored");
        let err = db
            .agent_record_launch_call(&agent.short_id)
            .await
            .expect_err("the call does not read");
        assert!(matches!(err, SettingsError::CorruptRow(_)), "{err}");
        assert!(!err.to_string().contains("hidden-word"), "{err}");
        assert!(!err.to_string().contains("from_a_later_build"), "{err}");
    }

    /// A name a starting or living agent holds is refused and both tables are
    /// unchanged. Once that agent ended, the name saves again with a new
    /// short id, and the holder lists first.
    #[tokio::test]
    async fn agent_record_a_held_name_is_refused_and_writes_nothing() {
        let (db, type_id) = db_with_type().await;
        let first = new_agent("aaaaaa", "builder-1", &type_id, "term-1");
        db.agent_record_save(&first).await.expect("first");
        let second = new_agent("bbbbbb", "builder-1", &type_id, "term-2");

        let before = both_tables(&db).await;
        let err = db
            .agent_record_save(&second)
            .await
            .expect_err("a held name must refuse while starting");
        assert_taken(&err, "name");
        assert!(err.to_string().contains("builder-1"), "{err}");
        assert_eq!(both_tables(&db).await, before, "a refused save wrote");

        db.agent_record_mark_living(&first.short_id)
            .await
            .expect("living");
        let before = both_tables(&db).await;
        let err = db
            .agent_record_save(&second)
            .await
            .expect_err("a held name must refuse while living");
        assert_taken(&err, "name");
        assert_eq!(both_tables(&db).await, before, "a refused save wrote");

        let ended = db
            .agent_record_mark_ended(&first.short_id, at(1_800_000_100))
            .await
            .expect("ended");
        let again = db
            .agent_record_save(&second)
            .await
            .expect("the name saves again once its holder ended");
        assert_eq!(
            db.agent_record_holding_name("builder-1")
                .await
                .expect("by name"),
            Some(again.clone())
        );
        assert_eq!(
            db.agent_record_list(None).await.expect("list").items,
            vec![again, ended],
            "holders list first"
        );
    }

    /// The clock writes a time with its trailing zeros cut, so two start times
    /// within one second can differ in length and their text order is not their
    /// time order. The list gives the agent started first first, and a limit
    /// keeps it; on one instant the short id decides. Each case's older agent has
    /// the larger short id, so an order that missed the time would put it last.
    #[tokio::test]
    async fn agent_record_list_orders_by_start_time_not_by_text() {
        let at_nanos = |nanos: i64| at(1_800_000_000) + time::Duration::nanoseconds(nanos);
        assert!(
            utc_rfc3339(at_nanos(123_450_000))
                .expect("a time")
                .ends_with(".12345Z"),
            "the clock cuts zeros"
        );
        for (case, older, newer) in [
            ("a whole second, then half a second on", 0, 500_000_000),
            ("a microsecond that ends in zero", 123_450_000, 123_457_000),
            ("one nanosecond apart", 100, 101),
            ("one instant", 7, 7),
        ] {
            let (db, type_id) = db_with_type().await;
            let mut first = new_agent("bbbbbb", "builder-1", &type_id, "term-1");
            first.started_at = at_nanos(older);
            let mut second = new_agent("aaaaaa", "builder-2", &type_id, "term-2");
            second.started_at = at_nanos(newer);
            let first = db.agent_record_save(&first).await.expect("save");
            let second = db.agent_record_save(&second).await.expect("save");
            let want = if older == newer {
                vec![second, first]
            } else {
                vec![first, second]
            };
            let listed = db.agent_record_list(None).await.expect("list");
            assert_eq!(listed.items, want, "{case}");
            assert!(!listed.truncated, "{case}");
            let page = db.agent_record_list(Some(1)).await.expect("a page");
            assert_eq!(page.items, want[..1], "{case}: a page");
            assert!(page.truncated, "{case}: a page");
        }
    }

    /// A terminal a starting or living agent holds is refused and both tables
    /// are unchanged; once that agent ended, the terminal saves again.
    #[tokio::test]
    async fn agent_record_a_held_terminal_is_refused_and_writes_nothing() {
        let (db, type_id) = db_with_type().await;
        let first = new_agent("aaaaaa", "builder-1", &type_id, "term-1");
        db.agent_record_save(&first).await.expect("first");
        let second = new_agent("bbbbbb", "builder-2", &type_id, "term-1");

        let before = both_tables(&db).await;
        let err = db
            .agent_record_save(&second)
            .await
            .expect_err("a held terminal must refuse");
        assert_taken(&err, "terminal");
        assert_eq!(both_tables(&db).await, before, "a refused save wrote");

        db.agent_record_mark_living(&first.short_id)
            .await
            .expect("living");
        db.agent_record_mark_ended(&first.short_id, at(1_800_000_100))
            .await
            .expect("ended");
        db.agent_record_save(&second)
            .await
            .expect("the terminal saves again once its holder ended");
    }

    /// A short id given before is refused, after its agent ended and after a
    /// failed start's removal, and both tables are unchanged.
    #[tokio::test]
    async fn agent_record_a_short_id_given_before_is_refused() {
        let (db, type_id) = db_with_type().await;
        let ended = new_agent("aaaaaa", "builder-1", &type_id, "term-1");
        db.agent_record_save(&ended).await.expect("save");
        db.agent_record_mark_living(&ended.short_id)
            .await
            .expect("living");
        db.agent_record_mark_ended(&ended.short_id, at(1_800_000_100))
            .await
            .expect("ended");
        let removed = new_agent("bbbbbb", "builder-2", &type_id, "term-2");
        db.agent_record_save(&removed).await.expect("save");
        db.agent_record_remove_failed_start(&removed.short_id)
            .await
            .expect("removed");

        for reused in ["aaaaaa", "bbbbbb"] {
            let before = both_tables(&db).await;
            let err = db
                .agent_record_save(&new_agent(reused, "builder-9", &type_id, "term-9"))
                .await
                .expect_err("a given id must refuse");
            assert_taken(&err, "short_id");
            assert_eq!(
                both_tables(&db).await,
                before,
                "{reused}: a refused save wrote"
            );
        }
        db.agent_record_save(&new_agent("cccccc", "builder-9", &type_id, "term-9"))
            .await
            .expect("control: a new id saves");
    }

    /// An unknown type id, an empty name, an empty terminal and a folder that
    /// is not absolute are each refused naming their field, and both tables
    /// are unchanged after each.
    #[tokio::test]
    async fn agent_record_bad_fields_are_refused_with_their_field() {
        let (db, type_id) = db_with_type().await;
        db.agent_record_save(&new_agent("aaaaaa", "builder-1", &type_id, "term-1"))
            .await
            .expect("a stored agent, so unchanged is not vacuous");
        let good = || new_agent("bbbbbb", "builder-2", &type_id, "term-2");
        let mut cases: Vec<(&str, NewAgentRecord)> = Vec::new();
        let mut unknown_type = good();
        unknown_type.type_id = "00000000-0000-4000-8000-000000000000".to_owned();
        cases.push(("type_id", unknown_type));
        for blank in ["", "  "] {
            let mut empty_name = good();
            empty_name.name = blank.to_owned();
            cases.push(("name", empty_name));
            let mut empty_terminal = good();
            empty_terminal.terminal = Some(blank.to_owned());
            cases.push(("terminal", empty_terminal));
        }
        let mut relative_start = good();
        relative_start.start_folder = Utf8PathBuf::from("agents/bbbbbb");
        cases.push(("start_folder", relative_start));
        let mut relative_working = good();
        relative_working.working_folder = Some(Utf8PathBuf::from("lanes/bbbbbb"));
        cases.push(("working_folder", relative_working));

        for (want, agent) in cases {
            let before = both_tables(&db).await;
            let err = db
                .agent_record_save(&agent)
                .await
                .expect_err("a bad field must refuse");
            assert!(
                matches!(&err, SettingsError::InvalidAgentRecord { field, .. } if *field == want),
                "{want}: {err:?}"
            );
            assert!(err.is_declaration_refusal(), "{err:?}");
            assert!(err.to_string().contains(want), "{err}");
            assert_eq!(
                both_tables(&db).await,
                before,
                "{want}: a refused save wrote"
            );
        }
        db.agent_record_save(&good())
            .await
            .expect("control: the same agent with good fields saves");
    }

    /// A failed start's removal deletes the row and frees its name and
    /// terminal; its short id stays given.
    #[tokio::test]
    async fn agent_record_remove_failed_start_frees_the_name_and_terminal_not_the_id() {
        let (db, type_id) = db_with_type().await;
        let failed = new_agent("aaaaaa", "builder-1", &type_id, "term-1");
        db.agent_record_save(&failed).await.expect("save");
        db.agent_record_remove_failed_start(&failed.short_id)
            .await
            .expect("removed");
        assert_eq!(
            db.agent_record_get(&failed.short_id).await.expect("get"),
            None
        );
        assert!(
            db.agent_short_ids_given()
                .await
                .expect("ids")
                .contains(&failed.short_id),
            "the id must stay given"
        );
        db.agent_record_save(&new_agent("bbbbbb", "builder-1", &type_id, "term-1"))
            .await
            .expect("the name and terminal save again");
        let err = db
            .agent_record_save(&new_agent("aaaaaa", "builder-2", &type_id, "term-2"))
            .await
            .expect_err("the removed start's id stays given");
        assert_taken(&err, "short_id");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_losing_bind_cannot_remove_the_winners_starting_record() {
        let (db, type_id) = db_with_type().await;
        let saved = new_agent("aaaaaa", "builder-1", &type_id, "term-1");
        db.agent_record_save(&saved).await.unwrap();
        let root = tempfile::tempdir().unwrap();
        let winner = crate::AgentHost::claim(root.path()).unwrap();
        let loser = crate::AgentHost::claim(root.path()).unwrap();
        db.agent_record_bind_host(&saved.short_id, &winner)
            .await
            .unwrap();
        let before = db.agent_record_get(&saved.short_id).await.unwrap().unwrap();
        assert_eq!(before.agent.host, winner.mark());
        assert!(
            db.agent_record_bind_host(&saved.short_id, &loser)
                .await
                .is_err()
        );
        assert!(
            !db.agent_record_remove_unclaimed_start(&saved.short_id)
                .await
                .unwrap()
        );
        assert_eq!(
            db.agent_record_get(&saved.short_id).await.unwrap(),
            Some(before)
        );
    }

    /// A failed start's removal deletes only the record it names: another
    /// starting record stays, and keeps its name.
    ///
    /// Red: in `agent_record_remove_failed_start`, change
    /// `WHERE short_id = ?1 AND state = ?2` to
    /// `WHERE (short_id = ?1 OR 1) AND state = ?2`.
    #[tokio::test]
    async fn agent_record_remove_failed_start_leaves_another_starting_record() {
        let (db, type_id) = db_with_type().await;
        let failed = new_agent("aaaaaa", "builder-1", &type_id, "term-1");
        db.agent_record_save(&failed).await.expect("save");
        let other = new_agent("bbbbbb", "builder-2", &type_id, "term-2");
        db.agent_record_save(&other).await.expect("save");
        db.agent_record_remove_failed_start(&failed.short_id)
            .await
            .expect("removed");
        let kept = db
            .agent_record_get(&other.short_id)
            .await
            .expect("get")
            .expect("the other record is kept");
        assert_eq!(kept.state, AgentState::Starting);
        let holder = db
            .agent_record_holding_name("builder-2")
            .await
            .expect("get")
            .expect("the other record still holds its name");
        assert_eq!(holder.agent.short_id, other.short_id);
    }

    /// A removal of a living agent, an ended agent or an unknown id is
    /// refused, and the row is unchanged.
    #[tokio::test]
    async fn agent_record_remove_failed_start_refuses_a_living_an_ended_and_an_unknown_agent() {
        let (db, type_id) = db_with_type().await;
        let living = new_agent("aaaaaa", "builder-1", &type_id, "term-1");
        db.agent_record_save(&living).await.expect("save");
        db.agent_record_mark_living(&living.short_id)
            .await
            .expect("living");
        let ended = new_agent("bbbbbb", "builder-2", &type_id, "term-2");
        db.agent_record_save(&ended).await.expect("save");
        db.agent_record_mark_living(&ended.short_id)
            .await
            .expect("living");
        db.agent_record_mark_ended(&ended.short_id, at(1_800_000_100))
            .await
            .expect("ended");

        for (short_id, found) in [
            (&living.short_id, AgentState::Living),
            (&ended.short_id, AgentState::Ended),
        ] {
            let before = both_tables(&db).await;
            let err = db
                .agent_record_remove_failed_start(short_id)
                .await
                .expect_err("only a starting agent is removed");
            assert_state_refused(&err, found);
            assert_eq!(both_tables(&db).await, before, "a refused removal wrote");
        }
        let before = both_tables(&db).await;
        let err = db
            .agent_record_remove_failed_start(&id("zzzzzz"))
            .await
            .expect_err("an unknown id must refuse");
        assert!(
            matches!(&err, SettingsError::AgentRecordNotFound { short_id } if short_id == "zzzzzz"),
            "{err:?}"
        );
        assert_eq!(both_tables(&db).await, before, "a refused removal wrote");
    }

    /// A removal that comes after the agent was marked living is refused, and
    /// the living row stays as it was.
    #[tokio::test]
    async fn agent_record_a_late_removal_after_mark_living_is_refused() {
        let (db, type_id) = db_with_type().await;
        let agent = new_agent("aaaaaa", "builder-1", &type_id, "term-1");
        db.agent_record_save(&agent).await.expect("save");
        let living = db
            .agent_record_mark_living(&agent.short_id)
            .await
            .expect("living");
        let err = db
            .agent_record_remove_failed_start(&agent.short_id)
            .await
            .expect_err("a late removal must refuse");
        assert_state_refused(&err, AgentState::Living);
        assert_eq!(
            db.agent_record_get(&agent.short_id).await.expect("get"),
            Some(living)
        );
    }

    /// Each state write refuses an agent in another state than it expects,
    /// with the state found, and changes nothing.
    #[tokio::test]
    async fn agent_record_state_writes_refuse_the_wrong_state() {
        let (db, type_id) = db_with_type().await;
        let agent = new_agent("aaaaaa", "builder-1", &type_id, "term-1");
        db.agent_record_save(&agent).await.expect("save");

        let before = both_tables(&db).await;
        let err = db
            .agent_record_mark_ended(&agent.short_id, at(1_800_000_100))
            .await
            .expect_err("a starting agent cannot be ended");
        assert_state_refused(&err, AgentState::Starting);
        assert_eq!(both_tables(&db).await, before, "a refused end wrote");

        db.agent_record_mark_living(&agent.short_id)
            .await
            .expect("living");
        let before = both_tables(&db).await;
        let err = db
            .agent_record_mark_living(&agent.short_id)
            .await
            .expect_err("a second mark living must refuse");
        assert_state_refused(&err, AgentState::Living);
        assert_eq!(both_tables(&db).await, before, "a refused mark wrote");

        db.agent_record_mark_ended(&agent.short_id, at(1_800_000_100))
            .await
            .expect("ended");
        let before = both_tables(&db).await;
        let err = db
            .agent_record_mark_ended(&agent.short_id, at(1_800_000_200))
            .await
            .expect_err("a second end must refuse");
        assert_state_refused(&err, AgentState::Ended);
        let err = db
            .agent_record_mark_living(&agent.short_id)
            .await
            .expect_err("an ended agent cannot be marked living");
        assert_state_refused(&err, AgentState::Ended);
        assert_eq!(both_tables(&db).await, before, "a refused write wrote");

        for err in [
            db.agent_record_mark_living(&id("zzzzzz")).await,
            db.agent_record_mark_ended(&id("zzzzzz"), at(1_800_000_300))
                .await,
        ]
        .map(|result| result.expect_err("an unknown id must refuse"))
        {
            assert!(
                matches!(&err, SettingsError::AgentRecordNotFound { .. }),
                "{err:?}"
            );
            assert!(!err.is_declaration_refusal(), "{err:?}");
        }
    }

    /// Marking an agent ended changes its state, `ended_at` and `holds_name`
    /// and nothing else, the row's own id included.
    #[tokio::test]
    async fn agent_record_mark_ended_changes_state_ended_at_and_holds_name_only() {
        let (db, type_id) = db_with_type().await;
        let agent = new_agent("aaaaaa", "builder-1", &type_id, "term-1");
        db.agent_record_save(&agent).await.expect("save");
        let living = db
            .agent_record_mark_living(&agent.short_id)
            .await
            .expect("living");
        let uuid = "SELECT uuid FROM agent_records WHERE short_id = 'aaaaaa'";
        let uuid_before = rows_of(&db, uuid).await;
        let ended_at = at(1_800_000_100);
        let ended = db
            .agent_record_mark_ended(&agent.short_id, ended_at)
            .await
            .expect("ended");
        assert_eq!(
            ended,
            AgentRecord {
                state: AgentState::Ended,
                ended_at: Some(ended_at),
                holds_name: false,
                ..living
            }
        );
        assert_eq!(
            db.agent_record_get(&agent.short_id).await.expect("get"),
            Some(ended)
        );
        assert_eq!(rows_of(&db, uuid).await, uuid_before);
        assert_eq!(
            db.agent_record_holding_name("builder-1")
                .await
                .expect("by name"),
            None
        );
        assert_eq!(
            db.agent_record_holding_terminal("term-1")
                .await
                .expect("by terminal"),
            None
        );
    }

    /// The exits a record keeps, each written and read back by name: a code, zero among
    /// them, a signal, and an unknown end.
    const EXITS: [(&str, AgentExit); 4] = [
        ("exit 0", AgentExit::Exited(0)),
        ("exit 1", AgentExit::Exited(1)),
        ("signal 9", AgentExit::Signalled(9)),
        ("unknown", AgentExit::Unknown),
    ];

    /// A living agent marked ended keeps the exit its end gave, and every read gives it back:
    /// by short id and in the list. Fails when an exit is dropped, when a signal reads as a
    /// code, or when an unknown end reads as exit 0.
    #[tokio::test]
    async fn agent_record_an_ended_record_keeps_how_its_program_ended() {
        for (case, exit) in EXITS {
            let (db, type_id) = db_with_type().await;
            let agent = new_agent("aaaaaa", "builder-1", &type_id, "term-1");
            db.agent_record_save(&agent).await.expect("save");
            db.agent_record_mark_living(&agent.short_id)
                .await
                .expect("living");
            let ended = db
                .agent_record_mark_ended_as(&agent.short_id, at(1_800_000_100), exit)
                .await
                .expect("ended");
            assert_eq!(ended.exit, exit, "{case}: as written");
            let read = db
                .agent_record_get(&agent.short_id)
                .await
                .expect("get")
                .expect("the record");
            assert_eq!(read.exit, exit, "{case}: by short id");
            let listed = db.agent_record_list(None).await.expect("list");
            assert_eq!(listed.items[0].exit, exit, "{case}: in the list");
        }
    }

    /// A stored exit this build cannot read fails the read with its own error, which names the
    /// column and the agent: both cells set, or a number past `i32`. Fails when such a row
    /// reads as any exit.
    #[tokio::test]
    async fn agent_record_an_exit_that_does_not_read_fails_the_read() {
        let cases = [
            ("both set", "exit_code = 1, exit_signal = 9", "both set"),
            ("a code too big", "exit_code = 4294967296", "exit_code"),
            (
                "a signal too big",
                "exit_signal = -4294967296",
                "exit_signal",
            ),
        ];
        for (case, set, named) in cases {
            let (db, type_id) = db_with_type().await;
            let agent = new_agent("aaaaaa", "builder-1", &type_id, "term-1");
            db.agent_record_save(&agent).await.expect("save");
            db.conn()
                .execute(
                    &format!("UPDATE agent_records SET {set} WHERE short_id = 'aaaaaa'"),
                    (),
                )
                .await
                .expect("cells written around the store");
            let err = db
                .agent_record_get(&agent.short_id)
                .await
                .expect_err("the read must fail");
            assert!(
                matches!(&err, SettingsError::CorruptRow(m)
                    if m.contains(named) && m.contains("aaaaaa")),
                "{case}: {err:?}"
            );
        }
    }

    /// Red: leave every starting record to its launcher even when no launcher claimed it.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_observed_terminal_end_and_a_host_bind_cannot_both_win() {
        let (db, ty) = db_with_type().await;
        let root = tempfile::tempdir().expect("hosts");
        let host = crate::AgentHost::claim(root.path()).expect("claim");
        for (id, terminal, bound) in [("aaaaaa", "term-1", false), ("bbbbbb", "term-2", true)] {
            let start = new_agent(id, id, &ty, terminal);
            db.agent_record_save(&start).await.expect("save");
            let ended = db
                .end_terminal_after_read(
                    terminal,
                    at(1_800_000_100),
                    AgentExit::Signalled(1),
                    || async {
                        if bound {
                            db.agent_record_bind_host(&start.short_id, &host)
                                .await
                                .expect("bind between read and write");
                        }
                    },
                )
                .await
                .expect("end");
            assert_eq!(ended, None, "no duty owner");
            let kept = db.agent_record_get(&start.short_id).await.expect("read");
            if bound {
                let record = kept.expect("the launcher still owns its start");
                assert!(record.holds_name);
                assert_eq!(record.state, AgentState::Starting);
                assert_eq!(record.agent.host, host.mark());
            } else {
                assert_eq!(kept, None);
                assert!(
                    db.agent_short_ids_given()
                        .await
                        .expect("ids")
                        .contains(&start.short_id)
                );
                assert!(
                    db.agent_record_bind_host(&start.short_id, &host)
                        .await
                        .is_err()
                );
            }
        }
    }

    /// The end of a terminal ends the living or lost agent that holds it: its state,
    /// `ended_at`, `holds_name` and exit change, and its name can be saved again. A claimed starting
    /// agent that holds it is left to its launch: its row is unchanged, it still holds its
    /// name, and the launch's undo still removes it. The agent of another terminal keeps every
    /// column. Each state meets every exit. Fails when a living or lost holder is left holding
    /// its name, when the exit the terminal ended with is not kept, when a starting record is
    /// ended (its undo is then refused and an ended record is left for a program that never
    /// ran), or when the other agent's row changes.
    #[tokio::test]
    async fn agent_record_the_end_of_a_terminal_ends_a_living_or_lost_holder_not_a_claimed_start() {
        let ended_at = at(1_800_000_100);
        let states = [AgentState::Starting, AgentState::Living, AgentState::Lost];
        let cases = states
            .into_iter()
            .flat_map(|state| EXITS.into_iter().map(move |exit| (state, exit)));
        for (state, (case, exit)) in cases {
            let (db, type_id) = db_with_type().await;
            let mut agent = new_agent("aaaaaa", "builder-1", &type_id, "term-1");
            agent.host = Some(AgentHostMark {
                id: "123-456-0".to_owned(),
                lock: HostLockIdentity { dev: 7, ino: 42 },
                boot: Some("boot-1".to_owned()),
            });
            let saved = db.agent_record_save(&agent).await.expect("save");
            let other = new_agent("bbbbbb", "builder-2", &type_id, "term-2");
            db.agent_record_save(&other).await.expect("save the other");
            db.agent_record_mark_living(&other.short_id)
                .await
                .expect("the other is living");
            db.conn()
                .execute(
                    "UPDATE agent_records SET state = ?1 WHERE short_id = 'aaaaaa'",
                    [Value::Text(state.as_str().to_owned())],
                )
                .await
                .expect("the state, as its own write leaves it");
            let other_row = "SELECT * FROM agent_records WHERE short_id = 'bbbbbb'";
            let other_before = rows_of(&db, other_row).await;
            let own_row = "SELECT * FROM agent_records WHERE short_id = 'aaaaaa'";
            let own_before = rows_of(&db, own_row).await;

            let ended = db
                .agent_record_end_holding_terminal("term-1", ended_at, exit)
                .await
                .expect("the end");
            assert_eq!(
                rows_of(&db, other_row).await,
                other_before,
                "{state:?}, {case}"
            );
            if state == AgentState::Starting {
                assert_eq!(ended, None, "{state:?}, {case}");
                assert_eq!(rows_of(&db, own_row).await, own_before, "{state:?}, {case}");
                db.agent_record_remove_failed_start(&agent.short_id)
                    .await
                    .unwrap_or_else(|e| panic!("{state:?}, {case}: the undo is refused: {e}"));
                continue;
            }
            let want = AgentRecord {
                state: AgentState::Ended,
                ended_at: Some(ended_at),
                holds_name: false,
                exit,
                ..saved.clone()
            };
            assert_eq!(ended, Some(want.clone()), "{state:?}, {case}");
            assert_eq!(
                db.agent_record_get(&agent.short_id).await.expect("get"),
                Some(want),
                "{state:?}, {case}: read back"
            );
            db.agent_record_save(&new_agent("cccccc", "builder-1", &type_id, "term-1"))
                .await
                .unwrap_or_else(|e| {
                    panic!("{state:?}, {case}: the freed name is not saved again: {e}")
                });
        }
    }

    /// A launch whose terminal ended first still writes how its program ended: its record,
    /// ended by the terminal with the shell's signal, takes the program's own exit and keeps
    /// its first end time and its free name. An unknown end keeps the exit the terminal gave.
    /// The new agent that now holds the name and terminal keeps every column. Fails when the
    /// launch's write is refused, when it moves the end time or takes the name back, or when an
    /// unknown end erases the terminal's exit.
    #[tokio::test]
    async fn agent_record_the_launchs_end_after_its_terminals_end_keeps_the_programs_exit() {
        let terminal_end = AgentExit::Signalled(1);
        for (case, launch_end, kept) in [
            ("exit 3", AgentExit::Exited(3), AgentExit::Exited(3)),
            ("signal 9", AgentExit::Signalled(9), AgentExit::Signalled(9)),
            ("unknown", AgentExit::Unknown, terminal_end),
        ] {
            let (db, type_id) = db_with_type().await;
            let agent = new_agent("aaaaaa", "builder-1", &type_id, "term-1");
            db.agent_record_save(&agent).await.expect("save");
            db.agent_record_mark_living(&agent.short_id)
                .await
                .expect("living");
            let by_terminal = db
                .agent_record_end_holding_terminal("term-1", at(1_800_000_100), terminal_end)
                .await
                .expect("the terminal's end")
                .expect("its holder");
            let next = new_agent("bbbbbb", "builder-1", &type_id, "term-1");
            db.agent_record_save(&next).await.expect("the name is free");
            let next_row = "SELECT * FROM agent_records WHERE short_id = 'bbbbbb'";
            let next_before = rows_of(&db, next_row).await;

            let ended = db
                .agent_record_mark_ended_as(&agent.short_id, at(1_800_000_200), launch_end)
                .await
                .unwrap_or_else(|e| panic!("{case}: the launch's end is refused: {e}"));
            let want = AgentRecord {
                exit: kept,
                ..by_terminal
            };
            assert_eq!(ended, want, "{case}");
            assert_eq!(
                db.agent_record_get(&agent.short_id).await.expect("get"),
                Some(want),
                "{case}: read back"
            );
            assert_eq!(rows_of(&db, next_row).await, next_before, "{case}");
        }
    }

    /// The end of a terminal no living or lost agent holds writes nothing: one whose
    /// agent already ended keeps that agent's first end time, and one no agent ever held is a
    /// miss. Fails when either is read as a holder, or writes a row.
    #[tokio::test]
    async fn agent_record_the_end_of_a_terminal_no_agent_holds_writes_nothing() {
        let (db, type_id) = db_with_type().await;
        let agent = new_agent("aaaaaa", "builder-1", &type_id, "term-1");
        db.agent_record_save(&agent).await.expect("save");
        db.agent_record_mark_living(&agent.short_id)
            .await
            .expect("living");
        db.agent_record_mark_ended(&agent.short_id, at(1_800_000_100))
            .await
            .expect("ended");
        let before = both_tables(&db).await;
        for terminal in ["term-1", "term-9"] {
            let ended = db
                .agent_record_end_holding_terminal(
                    terminal,
                    at(1_800_000_200),
                    AgentExit::Exited(3),
                )
                .await
                .expect("the end");
            assert_eq!(ended, None, "{terminal}");
        }
        assert_eq!(both_tables(&db).await, before, "a miss wrote");
    }

    /// Of the agents whose records held a terminal, the read gives the one ended last at or
    /// after the time asked, never one that still holds it or one of another terminal, and
    /// writes nothing.
    ///
    /// Red: in `agent_record_ended_on_terminal_since`, change `.max_by_key(...)` to `.next()`
    /// over the unfiltered rows.
    #[tokio::test]
    async fn agent_record_the_agent_ended_last_on_a_terminal_since_a_time_is_found() {
        let (db, type_id) = db_with_type().await;
        // Saved one after another: a terminal is held by one record at a time.
        for (short_id, name, terminal, ended) in [
            ("bbbbbb", "builder-2", "term-1", Some(1_800_000_300)),
            ("aaaaaa", "builder-1", "term-1", Some(1_800_000_100)),
            ("dddddd", "builder-4", "term-2", Some(1_800_000_400)),
            ("cccccc", "builder-3", "term-1", None),
        ] {
            let agent = new_agent(short_id, name, &type_id, terminal);
            db.agent_record_save(&agent).await.expect("save");
            db.agent_record_mark_living(&agent.short_id)
                .await
                .expect("living");
            if let Some(ended) = ended {
                db.agent_record_mark_ended(&agent.short_id, at(ended))
                    .await
                    .expect("ended");
            }
        }
        let before = both_tables(&db).await;
        for (case, terminal, since, want) in [
            (
                "the one ended last",
                "term-1",
                1_800_000_050,
                Some("bbbbbb"),
            ),
            (
                "its end time itself",
                "term-1",
                1_800_000_300,
                Some("bbbbbb"),
            ),
            ("none ended since", "term-1", 1_800_000_301, None),
            ("another terminal", "term-2", 1_800_000_050, Some("dddddd")),
            ("a terminal never held", "term-9", 1_800_000_050, None),
        ] {
            let found = db
                .agent_record_ended_on_terminal_since(terminal, at(since))
                .await
                .expect("the read");
            assert_eq!(
                found.as_ref().map(|record| record.agent.short_id.as_str()),
                want,
                "{case}"
            );
            if let Some(record) = found {
                assert_eq!(record.state, AgentState::Ended, "{case}");
            }
        }
        assert_eq!(both_tables(&db).await, before, "a read wrote");
    }

    /// Of the agents under any of the spellings asked, the read gives the one started first
    /// after the time asked, ended or not, never the agent the read leaves out, one started at
    /// that time or before it, nor one of another name, and writes nothing.
    ///
    /// Red: in `agent_record_namesake_started_after`, change `>` to `>=`, `.min_by_key(...)` to
    /// `.max_by_key(...)`, or remove the filter on `not`.
    #[tokio::test]
    async fn agent_record_a_namesake_started_after_a_time_is_found() {
        let (db, type_id) = db_with_type().await;
        // Each record but the last is ended before the next takes its name.
        for (short_id, name, started, ended) in [
            ("aaaaaa", "builder-1", 1_800_000_100, true),
            ("cccccc", "builder-1", 1_800_000_300, true),
            ("bbbbbb", "builder-1", 1_800_000_200, true),
            ("dddddd", "builder-2", 1_800_000_400, false),
        ] {
            let mut agent = new_agent(short_id, name, &type_id, short_id);
            agent.started_at = at(started);
            db.agent_record_save(&agent).await.expect("save");
            if ended {
                db.agent_record_mark_living(&agent.short_id)
                    .await
                    .expect("living");
                db.agent_record_mark_ended(&agent.short_id, at(started + 50))
                    .await
                    .expect("ended");
            }
        }
        let before = both_tables(&db).await;
        let one = ["builder-1"].as_slice();
        for (case, names, not, after, want) in [
            (
                "the first after",
                one,
                "zzzzzz",
                1_800_000_150,
                Some("bbbbbb"),
            ),
            ("not its own start", one, "zzzzzz", 1_800_000_300, None),
            ("all after", one, "zzzzzz", 1_800_000_000, Some("aaaaaa")),
            (
                "the one left out",
                one,
                "aaaaaa",
                1_800_000_000,
                Some("bbbbbb"),
            ),
            (
                "a starting one",
                ["builder-2"].as_slice(),
                "zzzzzz",
                1_800_000_000,
                Some("dddddd"),
            ),
            (
                "another spelling",
                ["builder-9", "builder-2"].as_slice(),
                "zzzzzz",
                1_800_000_000,
                Some("dddddd"),
            ),
            (
                "the first of two spellings",
                ["builder-2", "builder-1"].as_slice(),
                "zzzzzz",
                1_800_000_000,
                Some("aaaaaa"),
            ),
            (
                "no such name",
                ["builder-9"].as_slice(),
                "zzzzzz",
                1_800_000_000,
                None,
            ),
            ("no spelling", [].as_slice(), "zzzzzz", 1_800_000_000, None),
        ] {
            let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
            let found = db
                .agent_record_namesake_started_after(&names, &id(not), at(after))
                .await
                .expect("the read");
            assert_eq!(
                found.as_ref().map(|record| record.agent.short_id.as_str()),
                want,
                "{case}"
            );
        }
        assert_eq!(both_tables(&db).await, before, "a read wrote");
    }

    /// A row whose state is a word this build does not know fails every read
    /// with its own error, which leaves the word out; it is never read as
    /// ended, and no state write passes it.
    #[tokio::test]
    async fn agent_record_an_unknown_state_word_fails_the_read() {
        let (db, type_id) = db_with_type().await;
        let agent = new_agent("aaaaaa", "builder-1", &type_id, "term-1");
        db.agent_record_save(&agent).await.expect("save");
        db.conn()
            .execute(
                "UPDATE agent_records SET state = 'paused' WHERE short_id = 'aaaaaa'",
                (),
            )
            .await
            .expect("a word written around the store");
        let before = both_tables(&db).await;

        let unknown = |err: &SettingsError| {
            matches!(err, SettingsError::UnknownAgentState { short_id } if short_id == "aaaaaa")
                && !err.to_string().contains("paused")
        };
        let err = db
            .agent_record_get(&agent.short_id)
            .await
            .expect_err("get must fail");
        assert!(unknown(&err), "{err:?}");
        let err = db
            .agent_record_holding_name("builder-1")
            .await
            .expect_err("by name must fail");
        assert!(unknown(&err), "{err:?}");
        let err = db
            .agent_record_holding_terminal("term-1")
            .await
            .expect_err("by terminal must fail");
        assert!(unknown(&err), "{err:?}");
        let err = db
            .agent_record_list(None)
            .await
            .expect_err("list must fail");
        assert!(unknown(&err), "{err:?}");
        let err = db
            .agent_held_names()
            .await
            .expect_err("held names must fail");
        assert!(unknown(&err), "{err:?}");
        assert_eq!(
            db.agent_short_ids_given().await.expect("ids given"),
            BTreeSet::from([agent.short_id.clone()]),
            "the ids ever given hold no state and stay readable"
        );
        let err = db
            .agent_record_mark_living(&agent.short_id)
            .await
            .expect_err("mark living must fail");
        assert!(unknown(&err), "{err:?}");
        let err = db
            .agent_record_mark_ended(&agent.short_id, at(1_800_000_100))
            .await
            .expect_err("mark ended must fail");
        assert!(unknown(&err), "{err:?}");
        let err = db
            .agent_record_remove_failed_start(&agent.short_id)
            .await
            .expect_err("removal must fail");
        assert!(unknown(&err), "{err:?}");
        let ended = db
            .agent_record_end_holding_terminal("term-1", at(1_800_000_100), AgentExit::Unknown)
            .await
            .expect("an unknown state is no holder to end");
        assert_eq!(ended, None);
        assert_eq!(both_tables(&db).await, before, "a failed write wrote");
    }

    /// A lost record reads back as lost, still holding its name and terminal, and keeps
    /// them against a new save; marking it ended or removing it as a failed start is refused
    /// with the state found and writes nothing. Fails when `lost` is not a known word, when a
    /// name read skips a lost holder, or when either write accepts a lost record.
    #[tokio::test]
    async fn agent_record_a_lost_record_keeps_its_name_and_refuses_both_writes() {
        let (db, type_id) = db_with_type().await;
        let agent = new_agent("aaaaaa", "builder-1", &type_id, "term-1");
        db.agent_record_save(&agent).await.expect("save");
        db.conn()
            .execute(
                "UPDATE agent_records SET state = 'lost' WHERE short_id = 'aaaaaa'",
                (),
            )
            .await
            .expect("lost, as the pass writes it");
        let before = both_tables(&db).await;

        let read = db
            .agent_record_get(&agent.short_id)
            .await
            .expect("get")
            .expect("the record");
        assert_eq!(read.state, AgentState::Lost);
        assert!(read.holds_name && read.ended_at.is_none(), "{read:?}");
        assert_eq!(AgentState::Lost.as_str(), "lost");
        assert_eq!(
            db.agent_record_holding_name("builder-1")
                .await
                .expect("by name"),
            Some(read.clone())
        );
        assert_eq!(
            db.agent_record_holding_terminal("term-1")
                .await
                .expect("by terminal"),
            Some(read.clone())
        );
        assert_eq!(
            db.agent_held_names().await.expect("held"),
            BTreeSet::from(["builder-1".to_owned()])
        );
        let err = db
            .agent_record_save(&new_agent("bbbbbb", "builder-1", &type_id, "term-2"))
            .await
            .expect_err("a lost record still holds its name");
        assert_taken(&err, "name");

        let err = db
            .agent_record_mark_ended(&agent.short_id, at(1_800_000_100))
            .await
            .expect_err("a lost record is not ended");
        assert_state_refused(&err, AgentState::Lost);
        let err = db
            .agent_record_remove_failed_start(&agent.short_id)
            .await
            .expect_err("a lost record is not removed");
        assert_state_refused(&err, AgentState::Lost);
        let err = db
            .agent_record_mark_living(&agent.short_id)
            .await
            .expect_err("a lost record is not marked living");
        assert_state_refused(&err, AgentState::Lost);
        assert_eq!(both_tables(&db).await, before, "a refused write wrote");
    }

    /// A record saved with a host reads that host back, its id, its lock identity and its boot
    /// id, from the three columns; one host column without the other, an identity that does not
    /// parse, or a boot id with no host, fails the read; a boot id of another shape is refused
    /// at the save. Fails when the save leaves any column out.
    #[tokio::test]
    async fn agent_record_the_saving_host_reads_back() {
        let (db, type_id) = db_with_type().await;
        let mut agent = new_agent("aaaaaa", "builder-1", &type_id, "term-1");
        agent.host = Some(AgentHostMark {
            id: "123-456-0".to_owned(),
            lock: HostLockIdentity { dev: 7, ino: 42 },
            boot: Some("boot-1".to_owned()),
        });
        let saved = db.agent_record_save(&agent).await.expect("save");
        assert_eq!(saved.agent, agent);
        assert_eq!(
            rows_of(
                &db,
                "SELECT host, host_lock, host_boot FROM agent_records WHERE short_id = 'aaaaaa'"
            )
            .await,
            vec![vec![
                Value::Text("123-456-0".to_owned()),
                Value::Text("7:42".to_owned()),
                Value::Text("boot-1".to_owned())
            ]]
        );
        assert_eq!(
            db.agent_record_get(&agent.short_id).await.expect("get"),
            Some(saved)
        );

        for corrupt in [
            "UPDATE agent_records SET host_lock = NULL WHERE short_id = 'aaaaaa'",
            "UPDATE agent_records SET host_lock = 'seven' WHERE short_id = 'aaaaaa'",
            "UPDATE agent_records SET host = NULL, host_lock = NULL WHERE short_id = 'aaaaaa'",
        ] {
            db.conn()
                .execute(corrupt, ())
                .await
                .expect("written around the store");
            let err = db
                .agent_record_get(&agent.short_id)
                .await
                .expect_err("a broken host fails the read");
            assert!(matches!(err, SettingsError::CorruptRow(_)), "{err:?}");
        }

        for (id, boot) in [("../elsewhere", None), ("123-456-1", Some("two words"))] {
            let mut bad = new_agent("bbbbbb", "builder-2", &type_id, "term-2");
            bad.host = Some(AgentHostMark {
                id: id.to_owned(),
                lock: HostLockIdentity { dev: 7, ino: 42 },
                boot: boot.map(str::to_owned),
            });
            let err = db
                .agent_record_save(&bad)
                .await
                .expect_err("a host id no claim gives, or a boot id no read gives");
            assert!(
                matches!(err, SettingsError::InvalidAgentRecord { field: "host", .. }),
                "{id} {boot:?}: {err:?}"
            );
        }
    }

    /// Runs `setup` as plain SQL, then [`crate::agent_records::insert_or_refuse`]
    /// for `agent`, in one transaction that is rolled back, and returns the
    /// insert's refusal. The setup goes around the checks, so only the unique
    /// indexes and the mapping meet it.
    async fn refusal_after(db: &SettingsDb, setup: String, agent: NewAgentRecord) -> SettingsError {
        let started_at = utc_rfc3339(agent.started_at).expect("a time");
        db.conn()
            .with_conn(move |conn| -> Result<SettingsError, SettingsError> {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                tx.execute_batch(&setup).seal()?;
                let refusal =
                    insert_or_refuse(&tx, &agent, started_at).expect_err("the insert must refuse");
                tx.rollback().seal()?;
                Ok(refusal)
            })
            .await
            .expect("the turn")
    }

    /// A unique-index refusal maps to the same typed refusal the checks give,
    /// for the name, the terminal and the short id; a constraint refusal no
    /// clash explains passes through as a backend error.
    #[tokio::test]
    async fn agent_record_a_unique_index_violation_maps_to_taken() {
        let (db, type_id) = db_with_type().await;
        let agent = || new_agent("aaaaaa", "builder-1", &type_id, "term-1");
        let holder = |name: &str, terminal: &str| {
            format!(
                "INSERT INTO agent_records (short_id, name, type_id, terminal, start_folder,
                     hylla_made_start_folder, working_folder, started_at, state, ended_at,
                     holds_name)
                 VALUES ('zzzzzz', '{name}', 't', '{terminal}', '/start', 0, NULL,
                     '2026-01-01T00:00:00Z', 'living', NULL, 1);"
            )
        };
        let cases = [
            ("name", holder("builder-1", "term-9")),
            ("terminal", holder("builder-9", "term-1")),
            (
                "short_id",
                "INSERT INTO agent_short_ids_given (short_id) VALUES ('aaaaaa');".to_owned(),
            ),
        ];
        let before = both_tables(&db).await;
        for (want, setup) in cases {
            let err = refusal_after(&db, setup, agent()).await;
            assert_taken(&err, want);
        }

        let err = refusal_after(
            &db,
            "CREATE TEMP TRIGGER agent_record_refuse_every_insert
                 BEFORE INSERT ON agent_records
                 BEGIN SELECT RAISE(ABORT, 'refused'); END;"
                .to_owned(),
            agent(),
        )
        .await;
        assert!(
            matches!(&err, SettingsError::Backend(_)) && is_constraint(&err),
            "{err:?}"
        );
        assert!(!err.is_declaration_refusal(), "{err:?}");
        assert_eq!(both_tables(&db).await, before, "a rolled-back setup stayed");
        db.agent_record_save(&agent())
            .await
            .expect("control: the same agent saves once nothing clashes");
    }

    /// The held names and the ids ever given read back in the forms B3's
    /// functions take: an ended agent's name is given again, its id is not.
    #[tokio::test]
    async fn agent_record_held_names_and_given_ids_feed_the_naming_functions() {
        let (db, type_id) = db_with_type().await;
        let rule = NamingRule::parse("{type}-{n}").expect("rule");
        // The second id draws `aaaaaa` again first, so it must be redrawn.
        let mut script = [0_u32; 6].into_iter().chain([0; 6]).chain([1; 6]);
        let mut draw = || script.next().expect("a scripted draw");

        let held = db.agent_held_names().await.expect("held");
        let given = db.agent_short_ids_given().await.expect("given");
        assert!(held.is_empty() && given.is_empty());
        let mut first = new_agent("zzzzzz", "unused", &type_id, "term-1");
        first.name = readable_name(&rule, "builder", &held).expect("a name");
        first.short_id = draw_short_id(&given, &mut draw).expect("an id");
        db.agent_record_save(&first).await.expect("save");
        assert_eq!(
            db.agent_held_names().await.expect("held"),
            BTreeSet::from(["builder-1".to_owned()])
        );
        db.agent_record_mark_living(&first.short_id)
            .await
            .expect("living");
        db.agent_record_mark_ended(&first.short_id, at(1_800_000_100))
            .await
            .expect("ended");

        let held = db.agent_held_names().await.expect("held");
        let given = db.agent_short_ids_given().await.expect("given");
        assert_eq!(given, BTreeSet::from([id("aaaaaa")]));
        let mut second = new_agent("zzzzzz", "unused", &type_id, "term-2");
        second.name = readable_name(&rule, "builder", &held).expect("a name");
        second.short_id = draw_short_id(&given, &mut draw).expect("an id");
        assert_eq!(
            (second.name.as_str(), second.short_id.as_str()),
            ("builder-1", "bbbbbb")
        );
        db.agent_record_save(&second).await.expect("save");
        assert_eq!(
            db.agent_short_ids_given().await.expect("given"),
            BTreeSet::from([id("aaaaaa"), id("bbbbbb")])
        );
    }

    /// A save is refused while a starting or living agent holds another
    /// spelling of its name, from either side of an alias, and writes
    /// nothing; once that agent ended, the name saves. Fails when the save
    /// checks only the literal name.
    #[tokio::test]
    async fn agent_record_another_spelling_of_a_held_name_is_taken() {
        let (db, type_id) = db_with_type().await;
        db.setting_set(
            crate::BOARD_ALIASES_KEY,
            &serde_json::json!({"aliases": {"b-old": "b-new"}}),
        )
        .await
        .expect("aliases");
        for (holder, asked, ids) in [
            ("b-old", "b-new", ("aaaaaa", "bbbbbb")),
            ("b-new", "b-old", ("cccccc", "dddddd")),
        ] {
            let held = new_agent(ids.0, holder, &type_id, &format!("term-{}", ids.0));
            db.agent_record_save(&held).await.expect("the holder saves");
            let before = both_tables(&db).await;
            let wanted = new_agent(ids.1, asked, &type_id, &format!("term-{}", ids.1));
            let err = db
                .agent_record_save(&wanted)
                .await
                .expect_err("another spelling is held");
            assert_taken(&err, "name");
            assert!(
                matches!(&err, SettingsError::AgentRecordTaken { value, .. } if value == asked),
                "{err:?}"
            );
            assert_eq!(both_tables(&db).await, before, "a refusal wrote");
            db.agent_record_mark_living(&held.short_id)
                .await
                .expect("living");
            db.agent_record_mark_ended(&held.short_id, at(1_800_000_100))
                .await
                .expect("ended");
            db.agent_record_save(&wanted)
                .await
                .expect("the name is free once its holder ended");
            db.agent_record_remove_failed_start(&wanted.short_id)
                .await
                .expect("cleared for the other side");
        }
        db.agent_record_save(&new_agent("eeeeee", "builder-1", &type_id, "term-e"))
            .await
            .expect("control: a name of no alias saves beside them");
    }

    /// An aliases row no reader takes says nothing of which spellings are
    /// one name, so a save is refused and writes nothing. Fails when a row
    /// that does not parse is read as no aliases.
    #[tokio::test]
    async fn agent_record_an_unreadable_aliases_row_refuses_the_save() {
        let (db, type_id) = db_with_type().await;
        db.setting_set(
            crate::BOARD_ALIASES_KEY,
            &serde_json::json!({"aliases": 42}),
        )
        .await
        .expect("a row no reader takes");
        let before = both_tables(&db).await;
        let err = db
            .agent_record_save(&new_agent("aaaaaa", "builder-1", &type_id, "term-1"))
            .await
            .expect_err("refused");
        assert!(matches!(err, SettingsError::CorruptRow(_)), "{err:?}");
        assert_eq!(both_tables(&db).await, before, "a refusal wrote");
    }
}
