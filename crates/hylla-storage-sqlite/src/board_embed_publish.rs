//! Vectors and failures a board embedding worker writes back.
//!
//! A publish writes through the store's own vector write, in the same
//! transaction as the queue rows it settles, so a vector and its queue row
//! never disagree. That write refuses a whole batch for one row whose text
//! moved on, and on a board text moves on all the time, so the publish first
//! sets such rows aside as changed: their newer text has its own queue row.
//! It takes only the content of a piece that waits in the queue; any other
//! write is set aside, so no vector or queue row is made for a node the
//! queue does not hold. It is the one writer the file's guard lets store a
//! board content vector in a claimed scope (`crate::board_embed_guard`).

use hylla_model::{HashHex, Locator, NodeId, Scope, Snapshot};
use hylla_storage::{EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite};
use rusqlite::Connection;

use crate::artifact_mutation::{bump_mutation_epoch, reject_applied_checkpoint};
use crate::board_embed_generation::require_generation;
use crate::board_embed_state::{
    BoardEmbedClock, BoardEmbedFence, BoardEmbedPhase, BoardEmbedRefused, BoardEmbedResult,
    ScopeKey,
};
use crate::window::{Layout, PerLayout, per_layout};
use crate::{SqliteError, SqliteStorage};

/// One failed try of a piece, as the worker saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardEmbedPieceFailure {
    pub node_id: NodeId,
    pub snapshot_start: Snapshot,
    /// The fingerprint of the text the try was made on, computed as
    /// [`EmbeddingWrite::expected_content_fingerprint`] is.
    pub content_fingerprint: HashHex,
    pub error: String,
    /// How long past the write's time the piece is due again.
    pub retry_in_ms: i64,
    /// At this many tries the piece is marked failed.
    pub max_tries: u32,
}

/// What one publish did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BoardEmbedPublished {
    /// Vectors written; their queue rows are gone.
    pub embedded: u64,
    /// Pieces too long for the model; their queue rows are marked so.
    pub too_long: u64,
    /// Pieces whose text changed or was deleted since they were read; nothing
    /// was written for them.
    pub changed: u64,
    /// Pieces that are not a waiting piece of the board's queue, or not its
    /// content facet; nothing was written for them.
    pub not_queued: u64,
}

/// The pieces of one page a worker did not send, by what becomes of each.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardEmbedSetAside {
    /// Due again `retry_in_ms` past the write's time.
    pub held: Vec<(NodeId, Snapshot)>,
    pub retry_in_ms: i64,
    /// Due again only after [`SqliteStorage::board_embed_unpark`].
    pub parked: Vec<(NodeId, Snapshot)>,
    /// Their queue rows are deleted.
    pub gone: Vec<(NodeId, Snapshot)>,
}

/// How many waiting rows one set-aside changed, of each kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BoardEmbedSetAsideCounts {
    pub held: u64,
    pub parked: u64,
    pub gone: u64,
}

/// The next try of a parked row: no time is due at it, so the page read,
/// which walks the due index, never reaches it. It is a value of the
/// existing column, so a board file needs no migration.
pub const BOARD_EMBED_PARKED_MS: i64 = i64::MAX;

const QUEUE_KEY: &str =
    "scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4 AND snapshot_start = ?5";

/// Written in the due index's terms and held to it, so a seek on that index
/// answers it: with no statistics the planner would walk the scope's whole
/// primary key instead.
const ANY_PARKED_SQL: &str = "SELECT EXISTS(SELECT 1
    FROM board_embed_queue INDEXED BY idx_board_embed_queue_due
    WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND state = 'waiting'
      AND coalesce(next_try_ms, 0) = ?4)";

const UNPARK_SQL: &str = "UPDATE board_embed_queue INDEXED BY idx_board_embed_queue_due
    SET next_try_ms = NULL
    WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND state = 'waiting'
      AND coalesce(next_try_ms, 0) = ?4";

/// Sets `next_try_ms` of each waiting row of `pieces`; how many it changed.
fn wait_until(
    tx: &Connection,
    key: &ScopeKey,
    pieces: &[(NodeId, Snapshot)],
    next_try_ms: i64,
) -> Result<u64, SqliteError> {
    let mut stmt = tx.prepare_cached(&format!(
        "UPDATE board_embed_queue SET next_try_ms = ?6 WHERE {QUEUE_KEY} AND state = 'waiting'"
    ))?;
    let mut changed = 0;
    for (node, version) in pieces {
        changed += stmt.execute((
            key.kind,
            &key.artifact,
            &key.branch,
            node.as_str(),
            version.value(),
            next_try_ms,
        ))? as u64;
    }
    Ok(changed)
}

/// The open row of one node: its start, locator, kind, name and content.
pub(crate) const OPEN_NODE_SQL: PerLayout = per_layout!(|w| {
    concat!(
    "SELECT snapshot_start, locator_json, CAST(kind AS BLOB), CAST(name AS BLOB), CAST(content AS BLOB)
         FROM nodes
         WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
           AND ",
    w::open!()
)
});

/// Whether the open row of `node` is still at `version` with text of
/// `fingerprint`, read and compared exactly as the vector write compares it.
fn still_current(
    tx: &Connection,
    layout: Layout,
    key: &ScopeKey,
    node: &NodeId,
    version: Snapshot,
    fingerprint: &HashHex,
) -> Result<Current, SqliteError> {
    let mut stmt = tx.prepare_cached(OPEN_NODE_SQL.get(layout))?;
    let mut rows = stmt.query((key.kind, &key.artifact, &key.branch, node.as_str()))?;
    let Some(row) = rows.next()? else {
        return Ok(Current::Moved);
    };
    let snapshot_start: i64 = row.get(0)?;
    let locator = row
        .get::<_, Option<String>>(1)?
        .as_deref()
        .map(serde_json::from_str::<Locator>)
        .transpose()?;
    let kind = crate::text::blob_text(row, 2, "kind")?.unwrap_or_default();
    let name = crate::text::blob_text(row, 3, "name")?.unwrap_or_default();
    let content = crate::text::blob_text(row, 4, "content")?;
    if rows.next()?.is_some() {
        return Ok(Current::Several);
    }
    if Snapshot::new(snapshot_start) != version {
        return Ok(Current::Moved);
    }
    let stored =
        hylla_model::content_fingerprint(&kind, &name, content.as_deref(), locator.as_ref());
    if stored != *fingerprint {
        return Ok(Current::Rewritten);
    }
    Ok(Current::Yes)
}

enum Current {
    Yes,
    /// The node has more than one open row: a corrupt file, which the vector
    /// write refuses and nothing else may act on.
    Several,
    /// The node has no open row at the write's version: it has a newer one or
    /// none. That version's queue row goes with it.
    Moved,
    /// The open row at the write's version holds other text. Its queue row
    /// stays: it waits for the new text.
    Rewritten,
}

/// Whether the queue row at `node` and `version` waits for a vector.
fn waiting(
    tx: &Connection,
    key: &ScopeKey,
    node: &NodeId,
    version: Snapshot,
) -> Result<bool, SqliteError> {
    let mut stmt = tx.prepare_cached(&format!(
        "SELECT EXISTS(SELECT 1 FROM board_embed_queue WHERE {QUEUE_KEY} AND state = 'waiting')"
    ))?;
    Ok(stmt.query_row(
        (
            key.kind,
            &key.artifact,
            &key.branch,
            node.as_str(),
            version.value(),
        ),
        |row| row.get(0),
    )?)
}

/// The writes that may go on to the vector write, with how many were set
/// aside as changed and as not queued.
struct Sorted {
    kept: Vec<EmbeddingWrite>,
    changed: u64,
    not_queued: u64,
}

/// Sets aside the writes that are not a waiting content piece of the queue,
/// and the changed writes, whose stale queue rows it removes.
fn sort_writes(
    tx: &Connection,
    layout: Layout,
    key: &ScopeKey,
    writes: &[EmbeddingWrite],
) -> Result<Sorted, SqliteError> {
    let mut kept = Vec::with_capacity(writes.len());
    let (mut changed, mut not_queued) = (0, 0);
    for write in writes {
        if write.facet != EmbeddingFacet::Content {
            not_queued += 1;
            continue;
        }
        let current = still_current(
            tx,
            layout,
            key,
            &write.node_id,
            write.expected_snapshot_start,
            &write.expected_content_fingerprint,
        )?;
        match current {
            Current::Yes => {
                if waiting(tx, key, &write.node_id, write.expected_snapshot_start)? {
                    kept.push(write.clone());
                } else {
                    not_queued += 1;
                }
            }
            // A corrupt node goes on to the vector write, which refuses the batch.
            Current::Several => kept.push(write.clone()),
            Current::Rewritten => changed += 1,
            Current::Moved => {
                changed += 1;
                tx.execute(
                    &format!("DELETE FROM board_embed_queue WHERE {QUEUE_KEY}"),
                    (
                        key.kind,
                        &key.artifact,
                        &key.branch,
                        write.node_id.as_str(),
                        write.expected_snapshot_start.value(),
                    ),
                )?;
            }
        }
    }
    Ok(Sorted {
        kept,
        changed,
        not_queued,
    })
}

/// Settles the waiting queue row of each write that was stored.
fn settle_queue(
    tx: &Connection,
    key: &ScopeKey,
    writes: &[EmbeddingWrite],
) -> Result<(), SqliteError> {
    for write in writes {
        let at = (
            key.kind,
            &key.artifact,
            &key.branch,
            write.node_id.as_str(),
            write.expected_snapshot_start.value(),
        );
        match write.outcome {
            EmbeddingOutcome::Embedded(_) => {
                tx.execute(
                    &format!("DELETE FROM board_embed_queue WHERE {QUEUE_KEY}"),
                    at,
                )?;
            }
            EmbeddingOutcome::RejectedOverCap => {
                tx.execute(
                    &format!(
                        "UPDATE board_embed_queue SET state = 'too_long', last_error = NULL, next_try_ms = NULL
                         WHERE {QUEUE_KEY}"
                    ),
                    at,
                )?;
            }
        }
    }
    Ok(())
}

impl SqliteStorage {
    /// Publishes a page of results for `generation`, in one transaction: the
    /// vectors and too-long marks through the store's own vector write, and
    /// the queue rows they settle. Only the content of a piece whose queue
    /// row waits is written; any other write is counted `not_queued` and
    /// writes nothing. A write whose node changed or went since it was read
    /// is counted `changed` and writes nothing. Refused while the scope
    /// closes, or when its model is another.
    ///
    /// # Errors
    /// Every error of the store's vector write, for the writes still current;
    /// storage failure. Any error rolls the whole publish back.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn board_embed_publish(
        &self,
        scope: &Scope,
        fence: &BoardEmbedFence,
        clock: &BoardEmbedClock,
        generation: &str,
        writes: Vec<EmbeddingWrite>,
    ) -> Result<BoardEmbedResult<BoardEmbedPublished>, SqliteError> {
        let layout = self.layout();
        let this = self.clone();
        let owned_scope = scope.clone();
        let generation = generation.to_owned();
        self.board_embed_fenced(scope, fence, clock, move |tx, key, held, _| {
            if let Err(refused) = require_generation(held, &generation) {
                return Ok(Err(refused));
            }
            if held.phase == BoardEmbedPhase::Closing {
                return Ok(Err(BoardEmbedRefused::WrongPhase(held.phase)));
            }
            let artifact = match &owned_scope {
                Scope::Artifact(artifact) => Some(artifact),
                Scope::Corpus => None,
            };
            if let Some(artifact) = artifact {
                reject_applied_checkpoint(tx, artifact, "board_embed_publish")?;
            }
            let Sorted {
                kept,
                changed,
                not_queued,
            } = sort_writes(tx, layout, key, &writes)?;
            let mut report = hylla_storage::EmbeddingApplyReport::default();
            if !kept.is_empty() {
                this.prevalidate_embedding_outcomes(tx, &kept)?;
                crate::board_embed_guard::ensure_guard(tx, layout)?;
                report = crate::board_embed_guard::with_pass(tx, key, || {
                    this.write_prevalidated_embedding_outcomes(tx, &owned_scope, &kept)
                })?;
                if let Some(artifact) = artifact {
                    bump_mutation_epoch(tx, artifact)?;
                }
            }
            settle_queue(tx, key, &kept)?;
            Ok(Ok(BoardEmbedPublished {
                embedded: report.embedded,
                too_long: report.rejected_over_cap,
                changed,
                not_queued,
            }))
        })
        .await
    }

    /// Counts one failed try of a waiting piece under `generation`: its error
    /// and when it is due again. At `max_tries` tries it is marked failed,
    /// and `next_try_ms` then holds the write's time, when it failed. A
    /// failed piece comes back to waiting when its text or the model
    /// changes, when someone asks
    /// ([`Self::board_embed_retry_failed_keys`]), or by itself after the
    /// worker's wait ([`Self::board_embed_retry_stale`]). A try of text
    /// that is no longer the piece's open text, at its version and
    /// fingerprint, touches nothing: that text's replacement has its own
    /// row. Returns whether a row was marked. Refused when the scope's
    /// model is another.
    ///
    /// # Errors
    /// Storage failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn board_embed_piece_failed(
        &self,
        scope: &Scope,
        fence: &BoardEmbedFence,
        clock: &BoardEmbedClock,
        generation: &str,
        failure: &BoardEmbedPieceFailure,
    ) -> Result<BoardEmbedResult<bool>, SqliteError> {
        let layout = self.layout();
        let (failure, generation) = (failure.clone(), generation.to_owned());
        self.board_embed_fenced(scope, fence, clock, move |tx, key, held, now_ms| {
            if let Err(refused) = require_generation(held, &generation) {
                return Ok(Err(refused));
            }
            let current = still_current(
                tx,
                layout,
                key,
                &failure.node_id,
                failure.snapshot_start,
                &failure.content_fingerprint,
            )?;
            if !matches!(current, Current::Yes) {
                return Ok(Ok(false));
            }
            let marked = tx.execute(
                &format!(
                    "UPDATE board_embed_queue SET tries = tries + 1, last_error = ?6,
                         next_try_ms = CASE WHEN tries + 1 >= ?8 THEN ?9 ELSE ?7 END,
                         state = CASE WHEN tries + 1 >= ?8 THEN 'failed' ELSE state END
                     WHERE {QUEUE_KEY} AND state = 'waiting'"
                ),
                (
                    key.kind,
                    &key.artifact,
                    &key.branch,
                    failure.node_id.as_str(),
                    failure.snapshot_start.value(),
                    &failure.error,
                    now_ms.saturating_add(failure.retry_in_ms),
                    i64::from(failure.max_tries),
                    now_ms,
                ),
            )?;
            Ok(Ok(marked == 1))
        })
        .await
    }

    /// Sets a page's unsent pieces aside under `generation`, in one
    /// transaction, with no try counted: their tries, last error and state
    /// stay. Held rows are due again `retry_in_ms` past the write's time;
    /// parked rows only after [`Self::board_embed_unpark`]; gone rows are
    /// deleted, as their node, version or kind no longer gives the queue
    /// text to embed. Needs no fingerprint: new text starts its row afresh.
    /// A row that is not waiting, or no row, is left as it is. Refused when
    /// the scope's model is another.
    ///
    /// # Errors
    /// Storage failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn board_embed_set_aside(
        &self,
        scope: &Scope,
        fence: &BoardEmbedFence,
        clock: &BoardEmbedClock,
        generation: &str,
        aside: &BoardEmbedSetAside,
    ) -> Result<BoardEmbedResult<BoardEmbedSetAsideCounts>, SqliteError> {
        let (aside, generation) = (aside.clone(), generation.to_owned());
        self.board_embed_fenced(scope, fence, clock, move |tx, key, held, now_ms| {
            if let Err(refused) = require_generation(held, &generation) {
                return Ok(Err(refused));
            }
            let retry_at = now_ms.saturating_add(aside.retry_in_ms);
            let mut counts = BoardEmbedSetAsideCounts {
                held: wait_until(tx, key, &aside.held, retry_at)?,
                parked: wait_until(tx, key, &aside.parked, BOARD_EMBED_PARKED_MS)?,
                gone: 0,
            };
            let mut delete = tx.prepare_cached(&format!(
                "DELETE FROM board_embed_queue WHERE {QUEUE_KEY} AND state = 'waiting'"
            ))?;
            for (node, version) in &aside.gone {
                counts.gone += delete.execute((
                    key.kind,
                    &key.artifact,
                    &key.branch,
                    node.as_str(),
                    version.value(),
                ))? as u64;
            }
            Ok(Ok(counts))
        })
        .await
    }

    /// Holds one waiting piece back until `retry_in_ms` past the write's
    /// time: a set-aside of that piece alone. Returns whether a row was
    /// marked.
    ///
    /// # Errors
    /// Storage failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    #[allow(clippy::too_many_arguments)]
    pub async fn board_embed_defer(
        &self,
        scope: &Scope,
        fence: &BoardEmbedFence,
        clock: &BoardEmbedClock,
        generation: &str,
        node_id: &NodeId,
        snapshot_start: Snapshot,
        retry_in_ms: i64,
    ) -> Result<BoardEmbedResult<bool>, SqliteError> {
        let aside = BoardEmbedSetAside {
            held: vec![(node_id.clone(), snapshot_start)],
            retry_in_ms,
            ..BoardEmbedSetAside::default()
        };
        let counts = self
            .board_embed_set_aside(scope, fence, clock, generation, &aside)
            .await?;
        Ok(counts.map(|counts| counts.held == 1))
    }

    /// Makes every parked row of the scope due now, under `generation`, and
    /// returns how many there were. It first reads, with no lock, whether
    /// any row is parked; with none it writes nothing and takes no write
    /// lock, so asking on every turn costs one index seek. Refused, when a
    /// row is parked, as every fenced write is.
    ///
    /// # Errors
    /// A file with no queue; storage failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn board_embed_unpark(
        &self,
        scope: &Scope,
        fence: &BoardEmbedFence,
        clock: &BoardEmbedClock,
        generation: &str,
    ) -> Result<BoardEmbedResult<u64>, SqliteError> {
        let key = ScopeKey::of(scope);
        let steps = self.conn.read_steps();
        let any = self
            .conn
            .with_read(move |conn| {
                let mut statement = conn.prepare(ANY_PARKED_SQL)?;
                let any: bool = statement.query_row(
                    (key.kind, &key.artifact, &key.branch, BOARD_EMBED_PARKED_MS),
                    |row| row.get(0),
                )?;
                steps.add(&statement);
                Ok(any)
            })
            .await?;
        if !any {
            return Ok(Ok(0));
        }
        let generation = generation.to_owned();
        self.board_embed_fenced(scope, fence, clock, move |tx, key, held, _| {
            if let Err(refused) = require_generation(held, &generation) {
                return Ok(Err(refused));
            }
            let woken = tx.execute(
                UNPARK_SQL,
                (key.kind, &key.artifact, &key.branch, BOARD_EMBED_PARKED_MS),
            )?;
            Ok(Ok(woken as u64))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The open-row read takes its open test from the window home and keeps
    /// the text it had, so the statement cache sees the same text.
    #[test]
    fn the_open_node_read_keeps_its_text() {
        let layout = crate::window::Layout::NullOpen;
        assert_eq!(
            OPEN_NODE_SQL.get(layout),
            "SELECT snapshot_start, locator_json, CAST(kind AS BLOB), CAST(name AS BLOB), CAST(content AS BLOB)
         FROM nodes
         WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
           AND snapshot_end IS NULL"
        );
    }

    fn plan(sql: &str) -> Vec<String> {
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
        stmt.query_map(
            rusqlite::params!["artifact", "hylla.work", "main", BOARD_EMBED_PARKED_MS],
            |row| row.get(3),
        )
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("plan rows")
    }

    /// The check asked on every turn, and the wake-up, seek the due index;
    /// neither scans the queue.
    #[test]
    fn the_parked_check_and_the_unpark_use_the_due_index() {
        for sql in [ANY_PARKED_SQL, UNPARK_SQL] {
            let plan = plan(sql);
            assert!(
                plan.iter()
                    .any(|line| line.contains("idx_board_embed_queue_due")),
                "{sql}: {plan:?}"
            );
            assert!(
                !plan
                    .iter()
                    .any(|line| line.starts_with("SCAN board_embed_queue")),
                "{sql}: {plan:?}"
            );
        }
    }
}
