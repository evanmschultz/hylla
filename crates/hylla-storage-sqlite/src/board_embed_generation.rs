//! A change of embedding model on a board scope.
//!
//! Vectors of two models cannot be compared, so a new model first deletes
//! every open board vector of the scope (the close), then queues the text
//! the queue never held: rows written before the queue existed (the fill).
//! Only when both are done are the scope's vectors valid. Each step is a
//! short fenced transaction over one page, so a board of any size never
//! holds the write lock for long, and a stop resumes where it ended.

use hylla_model::Scope;
use hylla_storage::EmbeddingFacet;
use rusqlite::{Connection, OptionalExtension};

use crate::board_embed_state::{
    BoardEmbedClock, BoardEmbedFence, BoardEmbedPhase, BoardEmbedRefused, BoardEmbedResult, Held,
    ScopeKey,
};
use crate::board_text::BOARD_TEXT_KINDS;
use crate::window::{Layout, in_layout};
use crate::{SqliteError, SqliteStorage};

/// Whether `board_embed_begin_generation` changed the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardEmbedGeneration {
    /// The scope already had this model; nothing was written.
    Unchanged,
    /// The model was set and the close begins.
    Begun,
}

/// One page of the close.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BoardEmbedClosePage {
    /// Open board vectors deleted.
    pub vectors_deleted: u64,
    /// Too-long marks cleared on open board rows.
    pub rejects_cleared: u64,
    /// Whether another page may find more; `false` means the fill begins.
    pub more: bool,
}

/// One page of the fill.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BoardEmbedFillPage {
    /// Queue rows added.
    pub queued: u64,
    /// Whether rows remain past the cursor; `false` means the vectors are valid.
    pub more: bool,
}

/// Refuses a call for a model other than the scope's own.
pub(crate) fn require_generation(held: &Held, generation: &str) -> BoardEmbedResult<()> {
    if held.generation.as_deref() == Some(generation) {
        Ok(())
    } else {
        Err(BoardEmbedRefused::WrongGeneration)
    }
}

fn require_phase(held: &Held, phase: BoardEmbedPhase) -> BoardEmbedResult<()> {
    if held.phase == phase {
        Ok(())
    } else {
        Err(BoardEmbedRefused::WrongPhase(held.phase))
    }
}

pub(crate) fn vectors_present(conn: &Connection) -> Result<bool, SqliteError> {
    Ok(conn.query_row(
        "SELECT count(*) = 1 FROM sqlite_master WHERE type = 'table' AND name = 'node_embeddings'",
        [],
        |row| row.get(0),
    )?)
}

/// `'work.card','work.comment',...`: every board text kind, files and run
/// steps included, so no vector of an earlier model is left among them.
pub(crate) fn kinds() -> String {
    BOARD_TEXT_KINDS
        .iter()
        .map(|kind| format!("'{kind}'"))
        .collect::<Vec<_>>()
        .join(",")
}

/// Up to `?4` open content vectors of the scope whose node, at any version,
/// is board text, or has no row left at all: a piece deleted outright leaves
/// a vector of no known model that nothing can reach. A closed vector row is
/// history and stays.
pub(crate) fn delete_vectors_sql(layout: Layout) -> String {
    format!(
        concat!(
            "DELETE FROM node_embeddings WHERE rowid IN (
            SELECT e.rowid FROM node_embeddings e
            WHERE e.scope_kind = ?1 AND e.artifact_id = ?2 AND e.branch = ?3
              AND e.facet = '{facet}' AND ",
            "{open_e}",
            "
              AND (EXISTS (SELECT 1 FROM nodes n
                  WHERE n.scope_kind = e.scope_kind AND n.artifact_id = e.artifact_id
                    AND n.branch = e.branch AND n.node_id = e.node_id AND n.kind IN ({kinds}))
                OR NOT EXISTS (SELECT 1 FROM nodes n
                  WHERE n.scope_kind = e.scope_kind AND n.artifact_id = e.artifact_id
                    AND n.branch = e.branch AND n.node_id = e.node_id))
            LIMIT ?4)"
        ),
        facet = EmbeddingFacet::Content.as_str(),
        kinds = kinds(),
        open_e = in_layout!(layout, |w| w::open!("e."))
    )
}

/// A too-long mark was made by the earlier model, so it is cleared with its
/// vectors: up to `?4` open board rows of the scope.
pub(crate) fn clear_rejects_sql(layout: Layout) -> String {
    format!(
        concat!(
            "UPDATE nodes SET embedding_rejected = 0 WHERE rowid IN (
            SELECT rowid FROM nodes
            WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
              AND ",
            "{open}",
            " AND embedding_rejected <> 0 AND kind IN ({kinds})
            LIMIT ?4)"
        ),
        kinds = kinds(),
        open = in_layout!(layout, |w| w::open!())
    )
}

fn close_page(
    tx: &Connection,
    layout: Layout,
    key: &ScopeKey,
    held: &Held,
    generation: &str,
    limit: u32,
) -> Result<BoardEmbedResult<BoardEmbedClosePage>, SqliteError> {
    if let Err(refused) = require_generation(held, generation)
        .and_then(|()| require_phase(held, BoardEmbedPhase::Closing))
    {
        return Ok(Err(refused));
    }
    crate::board_embed_guard::ensure_guard(tx, layout)?;
    let budget = i64::from(limit);
    let scope = (key.kind, &key.artifact, &key.branch);
    let vectors = if vectors_present(tx)? {
        tx.execute(
            &delete_vectors_sql(layout),
            (scope.0, scope.1, scope.2, budget),
        )?
    } else {
        0
    };
    let (vectors, left) = (vectors as i64, budget - vectors as i64);
    // Marks are cleared once the vectors are gone, so a page's scan of the
    // scope's rows runs only while few pages remain.
    let rejects = if left > 0 {
        tx.execute(
            &clear_rejects_sql(layout),
            (scope.0, scope.1, scope.2, left),
        )? as i64
    } else {
        0
    };
    let more = vectors == budget || rejects == left;
    if !more {
        tx.execute(
            "UPDATE board_embed_state SET phase = 'filling', fill_node_id = NULL, fill_version_start = NULL
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3",
            scope,
        )?;
    }
    Ok(Ok(BoardEmbedClosePage {
        vectors_deleted: vectors.unsigned_abs(),
        rejects_cleared: rejects.unsigned_abs(),
        more,
    }))
}

/// The key of the last row a page walks: the `?4`-th row of the scope past
/// the cursor, closed rows and rows of every kind counted, so a page reads
/// at most `limit` rows whatever they hold.
const PAGE_END_SQL: &str = "SELECT node_id, snapshot_start FROM nodes
    WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
      AND (node_id, snapshot_start) > (?4, ?5)
    ORDER BY node_id, snapshot_start
    LIMIT 1 OFFSET ?6";

/// Queues each row of the page that waits for a vector and has none: no
/// queue row (an existing one is kept as it is) and no open content vector
/// of its own version.
pub(crate) fn fill_sql(layout: Layout, vectors: bool, bounded: bool) -> String {
    let no_vector = if vectors {
        format!(
            concat!(
                " AND NOT EXISTS (SELECT 1 FROM node_embeddings e
                WHERE e.scope_kind = n.scope_kind AND e.artifact_id = n.artifact_id
                  AND e.branch = n.branch AND e.node_id = n.node_id
                  AND e.facet = '{}' AND e.snapshot_start = n.snapshot_start
                  AND ",
                "{open_e}",
                ")"
            ),
            EmbeddingFacet::Content.as_str(),
            open_e = in_layout!(layout, |w| w::open!("e."))
        )
    } else {
        String::new()
    };
    let upper = if bounded {
        " AND (n.node_id, n.snapshot_start) <= (?6, ?7)"
    } else {
        ""
    };
    format!(
        "INSERT INTO board_embed_queue (scope_kind, artifact_id, branch, node_id, snapshot_start)
         SELECT n.scope_kind, n.artifact_id, n.branch, n.node_id, n.snapshot_start FROM nodes n
         WHERE n.scope_kind = ?1 AND n.artifact_id = ?2 AND n.branch = ?3
           AND (n.node_id, n.snapshot_start) > (?4, ?5){upper}
           AND {qualifies}{no_vector}
         ON CONFLICT DO NOTHING",
        qualifies = crate::board_embed_queue::qualifies(layout, "n")
    )
}

fn fill_page(
    tx: &Connection,
    layout: Layout,
    key: &ScopeKey,
    held: &Held,
    generation: &str,
    limit: u32,
) -> Result<BoardEmbedResult<BoardEmbedFillPage>, SqliteError> {
    if let Err(refused) = require_generation(held, generation)
        .and_then(|()| require_phase(held, BoardEmbedPhase::Filling))
    {
        return Ok(Err(refused));
    }
    // Text written during the fill reaches the queue only through its
    // triggers, so a fill without them could miss a row behind the cursor.
    if !crate::board_embed_queue::triggers_current(tx, layout)? {
        return Ok(Err(BoardEmbedRefused::QueueTriggersMissing));
    }
    crate::board_embed_guard::ensure_guard(tx, layout)?;
    let scope = (key.kind, &key.artifact, &key.branch);
    let (node, version): (Option<String>, Option<i64>) = tx.query_row(
        "SELECT fill_node_id, fill_version_start FROM board_embed_state
         WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3",
        scope,
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    // No cursor yet: before every key, as no node id is empty.
    let (node, version) = (node.unwrap_or_default(), version.unwrap_or(i64::MIN));
    let end: Option<(String, i64)> = if limit == 0 {
        Some((node.clone(), version))
    } else {
        tx.query_row(
            PAGE_END_SQL,
            (
                scope.0,
                scope.1,
                scope.2,
                &node,
                version,
                i64::from(limit) - 1,
            ),
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
    };
    let vectors = vectors_present(tx)?;
    let queued = match &end {
        Some((end_node, end_version)) => tx.execute(
            &fill_sql(layout, vectors, true),
            (
                scope.0,
                scope.1,
                scope.2,
                &node,
                version,
                end_node,
                end_version,
            ),
        )?,
        None => tx.execute(
            &fill_sql(layout, vectors, false),
            (scope.0, scope.1, scope.2, &node, version),
        )?,
    };
    match &end {
        Some((end_node, end_version)) => tx.execute(
            "UPDATE board_embed_state SET fill_node_id = ?4, fill_version_start = ?5
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3",
            (scope.0, scope.1, scope.2, end_node, end_version),
        )?,
        None => tx.execute(
            "UPDATE board_embed_state SET phase = 'idle', vectors_valid = 1,
                 fill_node_id = NULL, fill_version_start = NULL
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3",
            scope,
        )?,
    };
    Ok(Ok(BoardEmbedFillPage {
        queued: queued as u64,
        more: end.is_some(),
    }))
}

impl SqliteStorage {
    /// Sets the scope's model to `generation`. The same model writes nothing.
    /// A different one, or the first, marks the vectors not valid, starts the
    /// close, ends any fill, and puts every failed or too-long queue row back
    /// to waiting: those marks were the earlier model's. A scope with no model
    /// yet is the same case, as vectors already in the file have no known
    /// model.
    ///
    /// # Errors
    /// Storage failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn board_embed_begin_generation(
        &self,
        scope: &Scope,
        fence: &BoardEmbedFence,
        clock: &BoardEmbedClock,
        generation: &str,
    ) -> Result<BoardEmbedResult<BoardEmbedGeneration>, SqliteError> {
        let layout = self.layout();
        let generation = generation.to_owned();
        self.board_embed_fenced(scope, fence, clock, move |tx, key, held, _| {
            // In place before the close, so no unfenced vector of the old
            // model can land behind it.
            crate::board_embed_guard::ensure_guard(tx, layout)?;
            if held.generation.as_deref() == Some(generation.as_str()) {
                return Ok(Ok(BoardEmbedGeneration::Unchanged));
            }
            let scope = (key.kind, &key.artifact, &key.branch);
            tx.execute(
                "UPDATE board_embed_state SET generation = ?4, vectors_valid = 0, phase = 'closing',
                     fill_node_id = NULL, fill_version_start = NULL
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3",
                (scope.0, scope.1, scope.2, &generation),
            )?;
            tx.execute(
                "UPDATE board_embed_queue SET state = 'waiting', tries = 0, last_error = NULL, next_try_ms = NULL
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND state IN ('failed', 'too_long')",
                scope,
            )?;
            Ok(Ok(BoardEmbedGeneration::Begun))
        })
        .await
    }

    /// Deletes up to `limit` open board vectors of the scope, then clears
    /// too-long marks with what is left of `limit`. When a page finds none
    /// of either left, the same transaction starts the fill. Refused unless
    /// the scope's model is `generation` and it is closing.
    ///
    /// # Errors
    /// Storage failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn board_embed_close_page(
        &self,
        scope: &Scope,
        fence: &BoardEmbedFence,
        clock: &BoardEmbedClock,
        generation: &str,
        limit: u32,
    ) -> Result<BoardEmbedResult<BoardEmbedClosePage>, SqliteError> {
        let layout = self.layout();
        let generation = generation.to_owned();
        self.board_embed_fenced(scope, fence, clock, move |tx, key, held, _| {
            close_page(tx, layout, key, held, &generation, limit)
        })
        .await
    }

    /// Walks the next `limit` rows of the scope past the stored cursor, in
    /// key order, and queues each one that waits for a vector and has none.
    /// When the walk reaches the end, the same transaction marks the vectors
    /// valid. Refused unless the scope's model is `generation`, it is
    /// filling, and the queue's triggers are all present as written.
    ///
    /// # Errors
    /// Storage failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn board_embed_fill_page(
        &self,
        scope: &Scope,
        fence: &BoardEmbedFence,
        clock: &BoardEmbedClock,
        generation: &str,
        limit: u32,
    ) -> Result<BoardEmbedResult<BoardEmbedFillPage>, SqliteError> {
        let layout = self.layout();
        let generation = generation.to_owned();
        self.board_embed_fenced(scope, fence, clock, move |tx, key, held, _| {
            fill_page(tx, layout, key, held, &generation, limit)
        })
        .await
    }
}
