//! The statements that write the validity window of a `node_embeddings` row.
//!
//! A production insert of an open row, a close, a reopen and a delete of a row
//! chosen by its window are spelled here, but for the board's paged delete of
//! open vectors in `board_embed_generation`. Migrations spell their own. Each
//! statement's text is load-bearing byte for byte, spacing and line breaks
//! included, for the reasons given in [`crate::window`].
//!
//! Statements that look alike differ on purpose, so they are not merged. A
//! close with a start guard reports the one row it changed. A close of whatever
//! is open for the facet reports nothing. Two statements with the same words
//! and different spacing are two statements.

use crate::window::{PerLayout, per_layout};

/// Opens a row: inserts a vector whose window starts at `?7` and has no end.
///
/// `write_prevalidated_embedding_outcomes` runs it with `tx.execute`, both for
/// a facet with no open row and after it closed the facet's earlier row; the
/// count is unused.
pub(crate) const INSERT_OPEN_SQL: &str = "INSERT INTO node_embeddings
                                    (scope_kind, artifact_id, branch, node_id, facet, embedding,
                                     snapshot_start, snapshot_end)
                                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL)";

/// Closes the open row of a facet that starts at `?6`, ending its window at
/// `?7`, and returns one row for it.
///
/// `close_retired_embedding_windows` runs it through `returned_rows` and
/// requires one changed row.
pub(crate) const CLOSE_RETIRED_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE node_embeddings SET snapshot_end = ?7
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                       AND node_id = ?4 AND facet = ?5 AND snapshot_start = ?6
                       AND ",
    w::open!(),
    "
                     RETURNING 1"
));

/// Closes the open row of a facet that starts at `?6`, ending its window at
/// `?7`, and returns one row for it.
///
/// `sweep_embedding_windows` runs it through `returned_rows` and counts the
/// row as retired when one row changed.
pub(crate) const CLOSE_SWEPT_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE node_embeddings SET snapshot_end = ?7
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND node_id = ?4 AND facet = ?5 AND snapshot_start = ?6
                   AND ",
    w::open!(),
    "
                 RETURNING 1"
));

/// Closes whatever row is open for a facet, ending its window at `?6`, with no
/// start guard.
///
/// `write_prevalidated_embedding_outcomes` runs it with `tx.execute`, before a
/// newer vector and for a node rejected over the cap; the count is unused.
pub(crate) const CLOSE_OPEN_FACET_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE node_embeddings SET snapshot_end = ?6
                                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                                   AND node_id = ?4 AND facet = ?5 AND ",
    w::open!()
));

/// Closes every open vector row of artifact `?2` on branch `?3` at `?1`.
///
/// `artifact`'s `delete_artifact` runs it with `tx.execute` when the file holds
/// the vector table; the count is unused.
pub(crate) const CLOSE_OPEN_OF_ARTIFACT_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE node_embeddings SET snapshot_end = ?1
                 WHERE scope_kind = 'artifact' AND artifact_id = ?2 AND branch = ?3 AND ",
    w::open!()
));

/// Deletes the open row of a facet that starts at `?6`, and returns one row
/// for it.
///
/// `close_retired_embedding_windows` runs it through `returned_rows` and
/// requires one changed row.
pub(crate) const DELETE_RETIRED_AT_START_SQL: PerLayout = per_layout!(|w| concat!(
    "DELETE FROM node_embeddings
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                       AND node_id = ?4 AND facet = ?5 AND snapshot_start = ?6
                       AND ",
    w::open!(),
    "
                     RETURNING 1"
));

/// Deletes the open row of a facet that starts at `?6`.
///
/// `write_prevalidated_embedding_outcomes` runs it with `tx.execute` for a
/// node rejected over the cap; the count is unused.
pub(crate) const DELETE_OPEN_AT_START_SQL: PerLayout = per_layout!(|w| concat!(
    "DELETE FROM node_embeddings
                                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                                   AND node_id = ?4 AND facet = ?5 AND snapshot_start = ?6
                                   AND ",
    w::open!()
));

/// Deletes every row of one artifact scope that starts at `?3`.
///
/// `invert_applied_candidate` runs it with `tx.execute` to drop the rows an
/// unpublished candidate opened; the count is unused.
pub(crate) const DELETE_STARTED_AT_SQL: &str = "DELETE FROM node_embeddings
                 WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                   AND snapshot_start = ?3";

/// Reopens every row of one artifact scope whose window ends at `?3`.
///
/// `invert_applied_candidate` runs it with `tx.execute` to undo the closes of
/// an unpublished candidate; the count is unused.
pub(crate) const REOPEN_ENDED_AT_SQL: &str = "UPDATE node_embeddings SET snapshot_end = NULL
                 WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                   AND snapshot_end = ?3";
