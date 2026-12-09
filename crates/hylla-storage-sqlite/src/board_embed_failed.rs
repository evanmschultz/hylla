//! The way back for a failed piece of board text: the list of failed rows,
//! a retry someone asks for, and the worker's own retry after a long wait.
//!
//! None of these writes a vector. A row put back to waiting is embedded by
//! the worker's publish, the one writer the file's guard lets store a board
//! vector.
//!
//! A failed row keeps when it failed in `next_try_ms`; see the queue's
//! table. Rows marked failed before that was kept read as the failure time
//! plus their last short wait.

use hylla_model::{NodeId, Scope, Snapshot};
use rusqlite::OptionalExtension;

use crate::board_embed_generation::require_generation;
use crate::board_embed_state::{BoardEmbedClock, BoardEmbedFence, BoardEmbedResult, ScopeKey};
use crate::{SqliteError, SqliteStorage};

/// One failed piece, as the list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardEmbedFailed {
    pub node_id: NodeId,
    pub snapshot_start: Snapshot,
    /// Failed tries counted.
    pub tries: u32,
    /// The class of the last failure, as the worker stored it.
    pub last_error: Option<String>,
    /// When it was marked failed, on the worker's clock.
    pub failed_at_ms: i64,
}

/// Written in the failed index's terms and held to it, oldest failure
/// first, after the row `(?4, ?5, ?6)`. The lone `>=` on the failure time
/// lets the index seek to the cursor; the rest decides ties.
const PAGE_SQL: &str = "SELECT node_id, snapshot_start, tries, last_error, coalesce(next_try_ms, 0)
    FROM board_embed_queue INDEXED BY idx_board_embed_queue_failed
    WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND state = 'failed'
      AND coalesce(next_try_ms, 0) >= ?4
      AND (coalesce(next_try_ms, 0) > ?4 OR node_id > ?5
           OR (node_id = ?5 AND snapshot_start > ?6))
    ORDER BY coalesce(next_try_ms, 0), node_id, snapshot_start
    LIMIT ?7";

const RETRY_KEY_SQL: &str = "UPDATE board_embed_queue
    SET state = 'waiting', tries = 0, last_error = NULL, next_try_ms = NULL
    WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
      AND snapshot_start = ?5 AND state = 'failed'";

/// Held to the failed index, so asking on every idle turn is one seek.
const ANY_STALE_SQL: &str = "SELECT EXISTS(SELECT 1
    FROM board_embed_queue INDEXED BY idx_board_embed_queue_failed
    WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND state = 'failed'
      AND coalesce(next_try_ms, 0) <= ?4)";

/// The one row the daily retry wakes: the oldest failure due, held to the
/// failed index in its order.
const OLDEST_STALE_SQL: &str = "SELECT node_id, snapshot_start
    FROM board_embed_queue INDEXED BY idx_board_embed_queue_failed
    WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND state = 'failed'
      AND coalesce(next_try_ms, 0) <= ?4
    ORDER BY coalesce(next_try_ms, 0), node_id, snapshot_start
    LIMIT 1";

/// One try is given back, so one more failure marks the row failed again.
const RETRY_STALE_SQL: &str = "UPDATE board_embed_queue
    SET state = 'waiting', tries = max(tries - 1, 0), next_try_ms = NULL
    WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
      AND snapshot_start = ?5 AND state = 'failed'";

impl SqliteStorage {
    /// Up to `limit` failed rows of `scope`, oldest failure first, after the
    /// row `after` when one is given.
    ///
    /// # Errors
    /// A file with no queue; a stored id that is not a node id; a try count
    /// past `u32`; storage failure.
    pub async fn board_embed_failed_page(
        &self,
        scope: &Scope,
        after: Option<&BoardEmbedFailed>,
        limit: u32,
    ) -> Result<Vec<BoardEmbedFailed>, SqliteError> {
        let key = ScopeKey::of(scope);
        let after = match after {
            Some(row) => (
                row.failed_at_ms,
                row.node_id.as_str().to_owned(),
                row.snapshot_start.value(),
            ),
            None => (i64::MIN, String::new(), i64::MIN),
        };
        let steps = self.conn.read_steps();
        self.conn
            .with_read(move |conn| {
                let mut statement = conn.prepare(PAGE_SQL)?;
                let mut rows = statement.query(rusqlite::params![
                    key.kind,
                    key.artifact,
                    key.branch,
                    after.0,
                    after.1,
                    after.2,
                    i64::from(limit)
                ])?;
                let mut page = Vec::new();
                while let Some(row) = rows.next()? {
                    let tries: i64 = row.get(2)?;
                    page.push(BoardEmbedFailed {
                        node_id: crate::reads::parse_node_id(&row.get::<_, String>(0)?)?,
                        snapshot_start: Snapshot::new(row.get(1)?),
                        tries: u32::try_from(tries).map_err(|_| {
                            SqliteError::CorruptRow(format!("board_embed_queue tries {tries}"))
                        })?,
                        last_error: row.get(3)?,
                        failed_at_ms: row.get(4)?,
                    });
                }
                drop(rows);
                steps.add(&statement);
                Ok(page)
            })
            .await
    }

    /// Puts the failed rows of `keys` back to waiting with no tries, in one
    /// transaction, and returns how many it put back. A key whose row is not
    /// failed, or has no row, is left as it is. Someone asks for it, so it
    /// takes no fence and no generation: every worker write checks that its
    /// row still waits, and a change of model puts failed rows back too.
    ///
    /// # Errors
    /// A file with no queue; storage failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn board_embed_retry_failed_keys(
        &self,
        scope: &Scope,
        keys: &[(NodeId, Snapshot)],
    ) -> Result<u64, SqliteError> {
        if keys.is_empty() {
            return Ok(0);
        }
        let key = ScopeKey::of(scope);
        let keys = keys.to_vec();
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                let mut put_back = 0;
                {
                    let mut statement = tx.prepare_cached(RETRY_KEY_SQL)?;
                    for (node, version) in &keys {
                        put_back += statement.execute((
                            key.kind,
                            &key.artifact,
                            &key.branch,
                            node.as_str(),
                            version.value(),
                        ))? as u64;
                    }
                }
                tx.commit()?;
                Ok(put_back)
            })
            .await
    }

    /// Puts the one row of the scope that failed longest ago, when that is
    /// `older_than_ms` or more, back to waiting under `generation`, due now,
    /// with one try given back, and returns how many it put back: 0 or 1.
    /// One row a call keeps texts that still fail from waking together;
    /// the worker asks only when no row of the scope is due, so a woken row
    /// is sent alone. It first reads, with no lock, whether any such row is
    /// there; with none it writes nothing and takes no write lock, so an
    /// idle turn's ask costs one index seek. Refused, when a row is due, as
    /// every fenced write is.
    ///
    /// # Errors
    /// A file with no queue; storage failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn board_embed_retry_stale(
        &self,
        scope: &Scope,
        fence: &BoardEmbedFence,
        clock: &BoardEmbedClock,
        generation: &str,
        older_than_ms: i64,
    ) -> Result<BoardEmbedResult<u64>, SqliteError> {
        let key = ScopeKey::of(scope);
        let cutoff = clock().saturating_sub(older_than_ms);
        let steps = self.conn.read_steps();
        let any = self
            .conn
            .with_read(move |conn| {
                let mut statement = conn.prepare(ANY_STALE_SQL)?;
                let any: bool = statement
                    .query_row((key.kind, &key.artifact, &key.branch, cutoff), |row| {
                        row.get(0)
                    })?;
                steps.add(&statement);
                Ok(any)
            })
            .await?;
        if !any {
            return Ok(Ok(0));
        }
        let generation = generation.to_owned();
        self.board_embed_fenced(scope, fence, clock, move |tx, key, held, now_ms| {
            if let Err(refused) = require_generation(held, &generation) {
                return Ok(Err(refused));
            }
            let cutoff = now_ms.saturating_sub(older_than_ms);
            let oldest: Option<(String, i64)> = tx
                .query_row(
                    OLDEST_STALE_SQL,
                    (key.kind, &key.artifact, &key.branch, cutoff),
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let Some((node, version)) = oldest else {
                return Ok(Ok(0));
            };
            let woken = tx.execute(
                RETRY_STALE_SQL,
                (key.kind, &key.artifact, &key.branch, node, version),
            )?;
            Ok(Ok(woken as u64))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    fn plan(sql: &str, params: impl rusqlite::Params) -> Vec<String> {
        let layout = crate::window::Layout::NullOpen;
        let mut conn = Connection::open_in_memory().expect("open");
        conn.execute_batch(
            "CREATE TABLE nodes (scope_kind TEXT, artifact_id TEXT, branch TEXT, node_id TEXT,
                 kind TEXT, name TEXT, snapshot_start INTEGER, snapshot_end INTEGER, content TEXT);",
        )
        .expect("nodes");
        crate::board_embed_queue::ensure_board_embed_queue(&mut conn, layout).expect("queue");
        let mut stmt = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .expect("plan");
        stmt.query_map(params, |row| row.get(3))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("plan rows")
    }

    /// The list, the check asked on every idle turn and the daily retry's pick
    /// seek the failed index, in its order; none scans or sorts the queue.
    #[test]
    fn the_failed_list_and_stale_check_use_the_failed_index() {
        let scope = ("artifact", "hylla.work", "main");
        let plans = [
            plan(
                PAGE_SQL,
                rusqlite::params![scope.0, scope.1, scope.2, 0, "", 0, 10],
            ),
            plan(
                ANY_STALE_SQL,
                rusqlite::params![scope.0, scope.1, scope.2, 0],
            ),
            plan(
                OLDEST_STALE_SQL,
                rusqlite::params![scope.0, scope.1, scope.2, 0],
            ),
        ];
        for plan in plans {
            println!("FAILED-PLAN {plan:?}");
            assert!(
                plan.iter().any(|line| line.starts_with("SEARCH")
                    && line.contains(crate::board_embed_queue::FAILED_INDEX)
                    && line.contains("<expr>")),
                "{plan:?}"
            );
            assert!(
                !plan
                    .iter()
                    .any(|line| line.starts_with("SCAN board_embed_queue")),
                "{plan:?}"
            );
            assert!(
                !plan.iter().any(|line| line.contains("TEMP B-TREE")),
                "{plan:?}"
            );
        }
    }
}
