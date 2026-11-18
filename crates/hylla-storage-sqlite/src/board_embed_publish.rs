//! Vectors and failures a board embedding worker writes back.
//!
//! A publish writes through the store's own vector write, in the same
//! transaction as the queue rows it settles, so a vector and its queue row
//! never disagree. That write refuses a whole batch for one row whose text
//! moved on, and on a board text moves on all the time, so the publish first
//! sets such rows aside as changed: their newer text has its own queue row.
//! It takes only the content of a piece that waits in the queue; any other
//! write is set aside, so no vector or queue row is made for a node the
//! queue does not hold.

use hylla_model::{HashHex, Locator, NodeId, Scope, Snapshot};
use hylla_storage::{EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite};
use rusqlite::Connection;

use crate::artifact_mutation::{bump_mutation_epoch, reject_applied_checkpoint};
use crate::board_embed_generation::require_generation;
use crate::board_embed_state::{
    BoardEmbedClock, BoardEmbedFence, BoardEmbedPhase, BoardEmbedRefused, BoardEmbedResult,
    ScopeKey,
};
use crate::{SqliteError, SqliteStorage};

/// One failed try of a piece, as the worker saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardEmbedPieceFailure {
    pub node_id: NodeId,
    pub version_start: Snapshot,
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

const QUEUE_KEY: &str =
    "scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4 AND version_start = ?5";

/// Whether the open row of `node` is still at `version` with text of
/// `fingerprint`, read and compared exactly as the vector write compares it.
fn still_current(
    tx: &Connection,
    key: &ScopeKey,
    node: &NodeId,
    version: Snapshot,
    fingerprint: &HashHex,
) -> Result<Current, SqliteError> {
    let mut stmt = tx.prepare_cached(
        "SELECT version_start, locator_json, CAST(kind AS BLOB), CAST(name AS BLOB), CAST(content AS BLOB)
         FROM nodes
         WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
           AND version_end IS NULL",
    )?;
    let mut rows = stmt.query((key.kind, &key.artifact, &key.branch, node.as_str()))?;
    let Some(row) = rows.next()? else {
        return Ok(Current::Moved);
    };
    let version_start: i64 = row.get(0)?;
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
    if Snapshot::new(version_start) != version {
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
            key,
            &write.node_id,
            write.expected_version_start,
            &write.expected_content_fingerprint,
        )?;
        match current {
            Current::Yes => {
                if waiting(tx, key, &write.node_id, write.expected_version_start)? {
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
                        write.expected_version_start.value(),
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
            write.expected_version_start.value(),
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
    pub async fn board_embed_publish(
        &self,
        scope: &Scope,
        fence: &BoardEmbedFence,
        clock: &BoardEmbedClock,
        generation: &str,
        writes: Vec<EmbeddingWrite>,
    ) -> Result<BoardEmbedResult<BoardEmbedPublished>, SqliteError> {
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
            } = sort_writes(tx, key, &writes)?;
            let mut report = hylla_storage::EmbeddingApplyReport::default();
            if !kept.is_empty() {
                this.prevalidate_embedding_outcomes(tx, &kept)?;
                report = this.write_prevalidated_embedding_outcomes(tx, &owned_scope, &kept)?;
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
    /// and when it is due again. At `max_tries` tries it is marked failed and
    /// waits for a person. A try of text that is no longer the piece's open
    /// text, at its version and fingerprint, touches nothing: that text's
    /// replacement has its own row. Returns whether a row was marked. Refused
    /// when the scope's model is another.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn board_embed_piece_failed(
        &self,
        scope: &Scope,
        fence: &BoardEmbedFence,
        clock: &BoardEmbedClock,
        generation: &str,
        failure: &BoardEmbedPieceFailure,
    ) -> Result<BoardEmbedResult<bool>, SqliteError> {
        let (failure, generation) = (failure.clone(), generation.to_owned());
        self.board_embed_fenced(scope, fence, clock, move |tx, key, held, now_ms| {
            if let Err(refused) = require_generation(held, &generation) {
                return Ok(Err(refused));
            }
            let current = still_current(
                tx,
                key,
                &failure.node_id,
                failure.version_start,
                &failure.content_fingerprint,
            )?;
            if !matches!(current, Current::Yes) {
                return Ok(Ok(false));
            }
            let marked = tx.execute(
                &format!(
                    "UPDATE board_embed_queue SET tries = tries + 1, last_error = ?6, next_try_ms = ?7,
                         state = CASE WHEN tries + 1 >= ?8 THEN 'failed' ELSE state END
                     WHERE {QUEUE_KEY} AND state = 'waiting'"
                ),
                (
                    key.kind,
                    &key.artifact,
                    &key.branch,
                    failure.node_id.as_str(),
                    failure.version_start.value(),
                    &failure.error,
                    now_ms.saturating_add(failure.retry_in_ms),
                    i64::from(failure.max_tries),
                ),
            )?;
            Ok(Ok(marked == 1))
        })
        .await
    }

    /// Holds a waiting piece back under `generation` until `retry_in_ms` past
    /// the write's time, with no try counted: its tries, last error and
    /// state stay. A piece policy holds back, or one read as gone, must not
    /// come back on every page read, nor use up its tries. Needs no
    /// fingerprint: it only changes when the piece is read again, and new
    /// text starts its row afresh. Returns whether a row was marked; a row
    /// that is not waiting, or no row, is left as it is. Refused when the
    /// scope's model is another.
    ///
    /// # Errors
    /// Storage failure.
    #[allow(clippy::too_many_arguments)]
    pub async fn board_embed_defer(
        &self,
        scope: &Scope,
        fence: &BoardEmbedFence,
        clock: &BoardEmbedClock,
        generation: &str,
        node_id: &NodeId,
        version_start: Snapshot,
        retry_in_ms: i64,
    ) -> Result<BoardEmbedResult<bool>, SqliteError> {
        let (node_id, generation) = (node_id.clone(), generation.to_owned());
        self.board_embed_fenced(scope, fence, clock, move |tx, key, held, now_ms| {
            if let Err(refused) = require_generation(held, &generation) {
                return Ok(Err(refused));
            }
            let marked = tx.execute(
                &format!(
                    "UPDATE board_embed_queue SET next_try_ms = ?6
                     WHERE {QUEUE_KEY} AND state = 'waiting'"
                ),
                (
                    key.kind,
                    &key.artifact,
                    &key.branch,
                    node_id.as_str(),
                    version_start.value(),
                    now_ms.saturating_add(retry_in_ms),
                ),
            )?;
            Ok(Ok(marked == 1))
        })
        .await
    }

    /// Puts every failed piece of the scope back to waiting with no tries. A
    /// person or an agent asks for it, so it takes no fence.
    ///
    /// # Errors
    /// A file with no queue; storage failure.
    pub async fn board_embed_retry_failed(&self, scope: &Scope) -> Result<u64, SqliteError> {
        let key = ScopeKey::of(scope);
        self.conn
            .with_conn(move |conn| {
                let count = conn.execute(
                    "UPDATE board_embed_queue SET state = 'waiting', tries = 0, last_error = NULL, next_try_ms = NULL
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND state = 'failed'",
                    (key.kind, &key.artifact, &key.branch),
                )?;
                Ok(count as u64)
            })
            .await
    }
}
