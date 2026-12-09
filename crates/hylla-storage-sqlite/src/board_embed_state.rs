//! The embedding worker's row for one board scope: `board_embed_state`.
//!
//! It holds who owns the work (a lease and an epoch, the fence every write
//! checks), which model the vectors belong to, whether they are all of that
//! model, the phase of a model change, and the provider's pause. The row is
//! made by the first claim; a scope with no row has no model and no valid
//! vectors. Claim and fenced writes judge expiry under the write lock, using
//! the caller's clock. A fenced release checks owner and epoch regardless of
//! expiry; an owner release frees the scope at any epoch. Every write reads
//! the file's stamp again under the write lock and refuses one this build does
//! not know.

use std::sync::Arc;

use hylla_model::Scope;
use rusqlite::{Connection, OptionalExtension};

use crate::board_embed_generation::require_generation;
use crate::schema::begin_checked_write;
use crate::{SqliteError, SqliteStorage, StoreRole, scope_columns};

/// The worker's clock, in milliseconds. A lease that ends while a writer
/// waits for the lock counts as expired when the writer checks it.
pub type BoardEmbedClock = Arc<dyn Fn() -> i64 + Send + Sync>;

pub(crate) const TABLE_SQL: &str = concat!(
    "CREATE TABLE IF NOT EXISTS board_embed_state (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    owner TEXT,
    epoch INTEGER NOT NULL DEFAULT 0 CHECK (epoch >= 0),
    lease_until_ms INTEGER,
    generation TEXT,
    vectors_valid INTEGER NOT NULL DEFAULT 0 CHECK (vectors_valid IN (0, 1)),
    phase TEXT NOT NULL DEFAULT 'closing' CHECK (phase IN ('closing','filling','idle')),
    fill_node_id TEXT,
    fill_version_start INTEGER,
    provider_failure TEXT,
    provider_failures INTEGER NOT NULL DEFAULT 0 CHECK (provider_failures >= 0),
    provider_next_probe_ms INTEGER,
    uuid TEXT NOT NULL ",
    hylla_sqlite::uuid_v4_default!(),
    ",
    PRIMARY KEY (scope_kind, artifact_id, branch)
) WITHOUT ROWID"
);

pub(crate) fn table_present(conn: &Connection) -> Result<bool, SqliteError> {
    Ok(conn.query_row(
        "SELECT count(*) = 1 FROM sqlite_master WHERE type = 'table' AND name = 'board_embed_state'",
        [],
        |row| row.get(0),
    )?)
}

/// The right to write for one scope: the owner, the epoch its claim got, and
/// when its lease ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardEmbedFence {
    pub owner: String,
    pub epoch: u64,
    pub lease_until_ms: i64,
}

/// Which part of the fence check failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardEmbedFenceLost {
    /// No one owns the scope.
    NotClaimed,
    /// Another owner holds the scope.
    OtherOwner,
    /// The scope was claimed again since, under a newer epoch.
    OldEpoch,
    /// The lease ended at or before the write's time.
    LeaseExpired,
}

/// Where a change of model stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardEmbedPhase {
    /// Vectors of an earlier model are being deleted.
    Closing,
    /// Text written before the queue is being queued.
    Filling,
    /// Only the queue's own rows are left to embed.
    Idle,
}

impl BoardEmbedPhase {
    fn parse(stored: &str) -> Result<Self, SqliteError> {
        match stored {
            "closing" => Ok(Self::Closing),
            "filling" => Ok(Self::Filling),
            "idle" => Ok(Self::Idle),
            other => Err(SqliteError::CorruptRow(format!(
                "board_embed_state phase {other:?}"
            ))),
        }
    }
}

/// Why a worker's write wrote nothing. None of these is a storage failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardEmbedRefused {
    FenceLost(BoardEmbedFenceLost),
    /// The scope's model is not the one the call names.
    WrongGeneration,
    /// The scope is in a phase this call may not run in.
    WrongPhase(BoardEmbedPhase),
    /// The queue's triggers are not all present as written, so text written
    /// during a fill could be missed.
    QueueTriggersMissing,
}

/// A worker's write: done, or refused with nothing written.
pub type BoardEmbedResult<T> = Result<T, BoardEmbedRefused>;

/// What search and counts read of a scope's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardEmbedState {
    pub generation: Option<String>,
    pub vectors_valid: bool,
    pub phase: BoardEmbedPhase,
    pub epoch: u64,
    pub owner: Option<String>,
    /// An owner is set and its lease ends after `now_ms`.
    pub lease_live: bool,
    /// When the lease ends, as stored; `None` with no owner.
    pub lease_until_ms: Option<i64>,
    pub provider_failure: Option<String>,
    pub provider_failures: u64,
    pub provider_next_probe_ms: Option<i64>,
}

/// A scope as the three key columns, owned so a retried operation can reuse it.
#[derive(Debug, Clone)]
pub(crate) struct ScopeKey {
    pub(crate) kind: &'static str,
    pub(crate) artifact: String,
    pub(crate) branch: String,
}

impl ScopeKey {
    pub(crate) fn of(scope: &Scope) -> Self {
        let (kind, artifact, branch) = scope_columns(scope);
        Self {
            kind,
            artifact: artifact.to_owned(),
            branch: branch.to_owned(),
        }
    }
}

/// The row's model and phase, as the fence check read them.
#[derive(Debug, Clone)]
pub(crate) struct Held {
    pub(crate) generation: Option<String>,
    pub(crate) phase: BoardEmbedPhase,
}

const KEY_WHERE: &str = "scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3";

fn to_epoch(stored: i64) -> Result<u64, SqliteError> {
    u64::try_from(stored)
        .map_err(|_| SqliteError::CorruptRow(format!("board_embed_state epoch {stored}")))
}

fn to_sql_epoch(epoch: u64) -> Result<i64, SqliteError> {
    i64::try_from(epoch)
        .map_err(|_| SqliteError::CorruptRow(format!("board_embed_state epoch {epoch}")))
}

/// The fence check every worker write runs first, inside its own transaction.
fn check_fence(
    tx: &Connection,
    key: &ScopeKey,
    fence: &BoardEmbedFence,
    lease_valid: impl FnOnce(i64) -> bool,
) -> Result<Result<Held, BoardEmbedFenceLost>, SqliteError> {
    let row = tx
        .query_row(
            &format!(
                "SELECT owner, epoch, lease_until_ms, generation, phase FROM board_embed_state WHERE {KEY_WHERE}"
            ),
            (key.kind, &key.artifact, &key.branch),
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, String>(4)?,
                ))
            },
        )
        .optional()?;
    let Some((owner, epoch, lease, generation, phase)) = row else {
        return Ok(Err(BoardEmbedFenceLost::NotClaimed));
    };
    let Some(owner) = owner else {
        return Ok(Err(BoardEmbedFenceLost::NotClaimed));
    };
    if owner != fence.owner {
        return Ok(Err(BoardEmbedFenceLost::OtherOwner));
    }
    if to_epoch(epoch)? != fence.epoch {
        return Ok(Err(BoardEmbedFenceLost::OldEpoch));
    }
    if !lease.is_some_and(lease_valid) {
        return Ok(Err(BoardEmbedFenceLost::LeaseExpired));
    }
    Ok(Ok(Held {
        generation,
        phase: BoardEmbedPhase::parse(&phase)?,
    }))
}

/// The row's owner, epoch and lease end, or `None` when the scope has no row.
type LeaseRow = (Option<String>, i64, Option<i64>);

fn read_lease(conn: &Connection, key: &ScopeKey) -> Result<Option<LeaseRow>, SqliteError> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT owner, epoch, lease_until_ms FROM board_embed_state WHERE {KEY_WHERE}"
            ),
            (key.kind, &key.artifact, &key.branch),
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?)
}

fn lease_live(row: &LeaseRow, now_ms: i64) -> bool {
    row.0.is_some() && row.2.is_some_and(|until| until > now_ms)
}

/// Claims an unowned or ended lease on `conn` under the next epoch, in one
/// immediate transaction. A lease seen live by a read outside the transaction
/// is refused without taking the write lock, so the claims a waiting worker
/// makes every turn never hold up the board's writes; the check inside the
/// transaction decides every claim that goes on.
fn claim(
    conn: &mut Connection,
    role: StoreRole,
    key: &ScopeKey,
    owner: &str,
    clock: &BoardEmbedClock,
    lease_ms: i64,
) -> Result<Option<BoardEmbedFence>, SqliteError> {
    if read_lease(conn, key)?.is_some_and(|row| lease_live(&row, clock())) {
        return Ok(None);
    }
    let (tx, _) = begin_checked_write(conn, role)?;
    let now_ms = clock();
    let until = now_ms.saturating_add(lease_ms);
    let epoch = match read_lease(&tx, key)? {
        None => {
            tx.execute(
                "INSERT INTO board_embed_state (scope_kind, artifact_id, branch, owner, epoch, lease_until_ms)
                 VALUES (?1, ?2, ?3, ?4, 1, ?5)",
                (key.kind, &key.artifact, &key.branch, owner, until),
            )?;
            1
        }
        Some(row) => {
            if lease_live(&row, now_ms) {
                return Ok(None);
            }
            let epoch = to_epoch(row.1)?.checked_add(1).ok_or_else(|| {
                SqliteError::CorruptRow("board_embed_state epoch overflow".to_owned())
            })?;
            tx.execute(
                &format!(
                    "UPDATE board_embed_state SET owner = ?4, epoch = ?5, lease_until_ms = ?6 WHERE {KEY_WHERE}"
                ),
                (
                    key.kind,
                    &key.artifact,
                    &key.branch,
                    owner,
                    to_sql_epoch(epoch)?,
                    until,
                ),
            )?;
            epoch
        }
    };
    tx.commit()?;
    Ok(Some(BoardEmbedFence {
        owner: owner.to_owned(),
        epoch,
        lease_until_ms: until,
    }))
}

pub(super) fn scan_state(conn: &Connection, scope: &Scope) -> Result<BoardEmbedState, SqliteError> {
    read_state(conn, &ScopeKey::of(scope), 0)
}

fn read_state(
    conn: &Connection,
    key: &ScopeKey,
    now_ms: i64,
) -> Result<BoardEmbedState, SqliteError> {
    let row = conn
        .query_row(
            &format!(
                "SELECT generation, vectors_valid, phase, epoch, owner, lease_until_ms,
                        provider_failure, provider_failures, provider_next_probe_ms
                 FROM board_embed_state WHERE {KEY_WHERE}"
            ),
            (key.kind, &key.artifact, &key.branch),
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, i64>(7)?,
                    row.get::<_, Option<i64>>(8)?,
                ))
            },
        )
        .optional()?;
    let Some((generation, valid, phase, epoch, owner, lease, failure, failures, probe)) = row
    else {
        return Ok(BoardEmbedState {
            generation: None,
            vectors_valid: false,
            phase: BoardEmbedPhase::Closing,
            epoch: 0,
            owner: None,
            lease_live: false,
            lease_until_ms: None,
            provider_failure: None,
            provider_failures: 0,
            provider_next_probe_ms: None,
        });
    };
    Ok(BoardEmbedState {
        generation,
        vectors_valid: valid != 0,
        phase: BoardEmbedPhase::parse(&phase)?,
        epoch: to_epoch(epoch)?,
        lease_live: owner.is_some() && lease.is_some_and(|until| until > now_ms),
        lease_until_ms: lease,
        owner,
        provider_failure: failure,
        provider_failures: u64::try_from(failures).map_err(|_| {
            SqliteError::CorruptRow(format!("board_embed_state provider_failures {failures}"))
        })?,
        provider_next_probe_ms: probe,
    })
}

impl SqliteStorage {
    /// Runs `write` in one immediate transaction after the fence check passes,
    /// with the time the check used. A refusal from the check or from `write`
    /// commits nothing.
    pub(crate) async fn board_embed_fenced<T, F>(
        &self,
        scope: &Scope,
        fence: &BoardEmbedFence,
        clock: &BoardEmbedClock,
        write: F,
    ) -> Result<BoardEmbedResult<T>, SqliteError>
    where
        F: Fn(&Connection, &ScopeKey, &Held, i64) -> Result<BoardEmbedResult<T>, SqliteError>
            + Send
            + Sync
            + 'static,
        T: Send + 'static,
    {
        let key = ScopeKey::of(scope);
        let fence = fence.clone();
        let clock = Arc::clone(clock);
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = begin_checked_write(conn, role)?;
                // Read only now that the write lock is held: a lease that
                // ended during the wait is judged ended.
                let now_ms = clock();
                let held = match check_fence(&tx, &key, &fence, |until| until > now_ms)? {
                    Ok(held) => held,
                    Err(lost) => return Ok(Err(BoardEmbedRefused::FenceLost(lost))),
                };
                let done = write(&tx, &key, &held, now_ms)?;
                if done.is_ok() {
                    tx.commit()?;
                }
                Ok(done)
            })
            .await
    }

    /// Claims `scope` for `owner` for `lease_ms` from the clock's time. A
    /// scope with no owner or an ended lease is claimed, and every claim
    /// raises the epoch by one, so every earlier fence stops working. `None`
    /// while any lease is live, the owner's own included: renew extends it.
    ///
    /// # Errors
    /// An epoch that would pass its range; storage failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn board_embed_claim(
        &self,
        scope: &Scope,
        owner: &str,
        clock: &BoardEmbedClock,
        lease_ms: i64,
    ) -> Result<Option<BoardEmbedFence>, SqliteError> {
        let key = ScopeKey::of(scope);
        let owner = owner.to_owned();
        let clock = Arc::clone(clock);
        let role = self.role;
        self.conn
            .with_conn(move |conn| claim(conn, role, &key, &owner, &clock, lease_ms))
            .await
    }

    /// Checks the stored fence and generation without extending the lease. The lease
    /// must be live and have at least `minimum_remaining_ms` left at the read.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn board_embed_admits(
        &self,
        scope: &Scope,
        fence: &BoardEmbedFence,
        clock: &BoardEmbedClock,
        generation: &str,
        minimum_remaining_ms: u64,
    ) -> Result<bool, SqliteError> {
        let key = ScopeKey::of(scope);
        let fence = fence.clone();
        let clock = Arc::clone(clock);
        let generation = generation.to_owned();
        self.conn
            .with_read(move |conn| {
                let held = check_fence(conn, &key, &fence, |until| {
                    let now = clock();
                    until > now && until.abs_diff(now) >= minimum_remaining_ms
                })?;
                Ok(held.is_ok_and(|held| require_generation(&held, &generation).is_ok()))
            })
            .await
    }

    /// Extends a live lease to `lease_ms` past the clock's time; the epoch
    /// stays. `None` when the fence no longer holds: another owner, a newer
    /// epoch, or an ended lease.
    ///
    /// # Errors
    /// Storage failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn board_embed_renew(
        &self,
        scope: &Scope,
        fence: &BoardEmbedFence,
        clock: &BoardEmbedClock,
        lease_ms: i64,
    ) -> Result<Option<BoardEmbedFence>, SqliteError> {
        let renewed = self
            .board_embed_fenced(scope, fence, clock, move |tx, key, _, now_ms| {
                let until = now_ms.saturating_add(lease_ms);
                tx.execute(
                    &format!("UPDATE board_embed_state SET lease_until_ms = ?4 WHERE {KEY_WHERE}"),
                    (key.kind, &key.artifact, &key.branch, until),
                )?;
                Ok(Ok(until))
            })
            .await?;
        Ok(renewed.ok().map(|until| BoardEmbedFence {
            lease_until_ms: until,
            ..fence.clone()
        }))
    }

    /// Gives up the scope if `fence`'s owner and epoch still hold it. Returns
    /// whether it did. The epoch stays, so the next claim raises it.
    ///
    /// # Errors
    /// Storage failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn board_embed_release(
        &self,
        scope: &Scope,
        fence: &BoardEmbedFence,
    ) -> Result<bool, SqliteError> {
        let key = ScopeKey::of(scope);
        let (owner, epoch) = (fence.owner.clone(), to_sql_epoch(fence.epoch)?);
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = begin_checked_write(conn, role)?;
                let released = tx.execute(
                    &format!(
                        "UPDATE board_embed_state SET owner = NULL, lease_until_ms = NULL
                         WHERE {KEY_WHERE} AND owner = ?4 AND epoch = ?5"
                    ),
                    (key.kind, &key.artifact, &key.branch, &owner, epoch),
                )? == 1;
                tx.commit()?;
                Ok(released)
            })
            .await
    }

    /// Gives up the scope if `owner` holds it, at any epoch: the lease a
    /// claim wrote whose answer its caller dropped. Returns whether it did.
    /// The epoch stays, so the next claim raises it.
    ///
    /// # Errors
    /// Storage failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn board_embed_release_owner(
        &self,
        scope: &Scope,
        owner: &str,
    ) -> Result<bool, SqliteError> {
        let key = ScopeKey::of(scope);
        let owner = owner.to_owned();
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = begin_checked_write(conn, role)?;
                let released = tx.execute(
                    &format!(
                        "UPDATE board_embed_state SET owner = NULL, lease_until_ms = NULL
                         WHERE {KEY_WHERE} AND owner = ?4"
                    ),
                    (key.kind, &key.artifact, &key.branch, &owner),
                )? == 1;
                tx.commit()?;
                Ok(released)
            })
            .await
    }

    /// The scope's row as search and counts need it, with the lease judged at
    /// `now_ms`. A scope with no row has no model and no valid vectors.
    ///
    /// # Errors
    /// A file with no state table; storage failure.
    pub async fn board_embed_state(
        &self,
        scope: &Scope,
        now_ms: i64,
    ) -> Result<BoardEmbedState, SqliteError> {
        let key = ScopeKey::of(scope);
        self.conn
            .with_read(move |conn| read_state(conn, &key, now_ms))
            .await
    }

    /// Records that the provider failed under `generation`: the reason, one
    /// more failure, and the next try `probe_in_ms` past the clock's time. No
    /// queue row's tries change: the text was not at fault. The pause lives
    /// in the row, so a new owner reads it too. Refused when the scope's
    /// model is another.
    ///
    /// # Errors
    /// Storage failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn board_embed_provider_failed(
        &self,
        scope: &Scope,
        fence: &BoardEmbedFence,
        clock: &BoardEmbedClock,
        generation: &str,
        reason: &str,
        probe_in_ms: i64,
    ) -> Result<BoardEmbedResult<()>, SqliteError> {
        let (reason, generation) = (reason.to_owned(), generation.to_owned());
        self.board_embed_fenced(scope, fence, clock, move |tx, key, held, now_ms| {
            if let Err(refused) = require_generation(held, &generation) {
                return Ok(Err(refused));
            }
            tx.execute(
                &format!(
                    "UPDATE board_embed_state SET provider_failure = ?4,
                         provider_failures = provider_failures + 1, provider_next_probe_ms = ?5
                     WHERE {KEY_WHERE}"
                ),
                (
                    key.kind,
                    &key.artifact,
                    &key.branch,
                    &reason,
                    now_ms.saturating_add(probe_in_ms),
                ),
            )?;
            Ok(Ok(()))
        })
        .await
    }

    /// Clears the provider's pause under `generation`. A piece that failed
    /// stays failed. Refused when the scope's model is another.
    ///
    /// # Errors
    /// Storage failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn board_embed_provider_recovered(
        &self,
        scope: &Scope,
        fence: &BoardEmbedFence,
        clock: &BoardEmbedClock,
        generation: &str,
    ) -> Result<BoardEmbedResult<()>, SqliteError> {
        let generation = generation.to_owned();
        self.board_embed_fenced(scope, fence, clock, move |tx, key, held, _| {
            if let Err(refused) = require_generation(held, &generation) {
                return Ok(Err(refused));
            }
            tx.execute(
                &format!(
                    "UPDATE board_embed_state SET provider_failure = NULL, provider_failures = 0,
                         provider_next_probe_ms = NULL
                     WHERE {KEY_WHERE}"
                ),
                (key.kind, &key.artifact, &key.branch),
            )?;
            Ok(Ok(()))
        })
        .await
    }
}
