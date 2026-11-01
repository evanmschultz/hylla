//! The whole queue as one reader may see it, a row per duty, so a planner can
//! join each row to the exact card version it was read against.
//!
//! Sight bounds this read. A row on a card the reader may not see is neither
//! returned nor counted, because a count of hidden rows tells a reader about that
//! work. The pin is the board's write number, which moves with every write, seen
//! or not: it says that something was written and nothing of what.

use std::collections::BTreeMap;
use std::fmt;

use hylla_model::{Node, NodeId, Snapshot};
use uuid::Uuid;

use crate::assignment::{Assignment, assignment_of};
use crate::queue::{QueueRules, sees_blocker};
use crate::queue_holes::{QueueHolesError, placement_from, unnamed};
use crate::sight::Place;
use crate::{WorkGraph, WorkNodeKind};

/// One duty as the queue holds it, joined to its card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueRow {
    /// The assignment as stored.
    pub assignment: Assignment,
    /// The key of the card it is on.
    pub card_key: String,
    /// The card's exact version at this read, or its last version once the
    /// card is no longer on the board.
    pub card_version: Uuid,
    /// False when the card is gone, so `card_version` names a closed version
    /// and the join is never mistaken for a live card.
    pub card_on_board: bool,
    /// Blockers the reader may be told of.
    pub blocked_by: Vec<NodeId>,
    /// Blockers the reader may not be told of: private, or no longer on the
    /// board, where nothing left proves they were not private.
    pub blocked_out_of_sight: usize,
}

/// One page of the queue, every row read at one pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueRows {
    /// The write this page was read at.
    pub snapshot: Snapshot,
    /// In assignment id order.
    pub rows: Vec<QueueRow>,
    /// Whether visible rows remain after this page.
    pub truncated: bool,
    /// Where the next page starts; present only when `truncated`.
    pub next: Option<QueueCursor>,
}

/// Where a drain of the queue stands. It carries the first page's pin, so every
/// page reads one board and a row written mid-drain cannot be silently skipped by
/// sorting before the cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueCursor {
    at: Snapshot,
    after: NodeId,
}

impl QueueCursor {
    /// Reads a cursor a page gave. Decided by its form alone and never by whether
    /// the row it names exists, so a cursor cannot probe for a hidden row.
    ///
    /// # Errors
    /// [`QueueHolesError::CursorInvalid`].
    pub fn parse(raw: &str) -> Result<Self, QueueHolesError> {
        let (at, after) = raw.split_once(':').ok_or(QueueHolesError::CursorInvalid)?;
        let at: i64 = at.parse().map_err(|_| QueueHolesError::CursorInvalid)?;
        let after: NodeId = serde_json::from_value(serde_json::Value::String(after.to_owned()))
            .map_err(|_| QueueHolesError::CursorInvalid)?;
        if at < 0 || WorkNodeKind::of_id(&after) != Some(WorkNodeKind::Assignment) {
            return Err(QueueHolesError::CursorInvalid);
        }
        Ok(Self {
            at: Snapshot::new(at),
            after,
        })
    }
}

impl fmt::Display for QueueCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.at.value(), self.after)
    }
}

impl WorkGraph {
    /// Each visible assignment, up to `limit` when one is given, from where
    /// `cursor` stands at the pin it carries, else at the latest write. Writes
    /// nothing.
    ///
    /// A deleted card's row is authorized by the card's last stored column, read
    /// against the CURRENT sight, as every row is, so a card going private during
    /// a drain leaves its later pages. A column since removed proves nothing, so
    /// such a row is left out, and the queue's holder closes it by the handle
    /// [`board_holes`](Self::board_holes) gives. Its own assignee reads no more of it,
    /// on [`queue_next`](Self::queue_next) or anywhere else, since the handle ends the
    /// duty without the key. A row that cannot prove where its card stood refuses the read
    /// rather than assuming it may be shown.
    ///
    /// # Errors
    /// [`QueueHolesError`], with nothing written.
    pub async fn queue_rows(
        &self,
        rules: Option<QueueRules<'_>>,
        cursor: Option<&QueueCursor>,
        limit: Option<usize>,
    ) -> Result<QueueRows, QueueHolesError> {
        let rules = rules.ok_or(QueueHolesError::QueueAbsent)?;
        let (at, stored) = match cursor {
            Some(cursor) => {
                if cursor.at > self.high_water().await? {
                    return Err(QueueHolesError::CursorInvalid);
                }
                (cursor.at, self.assignment_nodes_at(cursor.at).await?)
            }
            None => self.pinned_assignment_nodes().await?,
        };
        let head = self.queue_view_of(stored, &[], at).await?;
        let after = cursor.map(|cursor| cursor.after.as_str());
        // The gone cards' versions, read once, and only when a row reaches one.
        let mut latest: Option<BTreeMap<NodeId, Node>> = None;
        let mut rows = Vec::new();
        for id in head.ids_of(WorkNodeKind::Assignment) {
            if after.is_some_and(|after| id.as_str() <= after) {
                continue;
            }
            let assignment = head.node(&id).and_then(assignment_of).map_err(unnamed)?;
            let card = &assignment.record.card;
            let (column, card_key, card_version, card_on_board) = if head.ids_contains(card) {
                (
                    head.column_of(card).map_err(unnamed)?,
                    head.key(card).map_err(unnamed)?.to_owned(),
                    head.node_ref(card).map_err(unnamed)?.uuid,
                    true,
                )
            } else {
                if latest.is_none() {
                    // A row that cannot be read names no card here; the walk refuses it
                    // when it gets there, as it does past any cursor or limit.
                    let gone: Vec<NodeId> = head
                        .ids_of(WorkNodeKind::Assignment)
                        .iter()
                        .filter(|id| after.is_none_or(|after| id.as_str() > after))
                        .filter_map(|id| head.node(id).and_then(assignment_of).ok())
                        .map(|row| row.record.card)
                        .filter(|card| !head.ids_contains(card))
                        .collect();
                    latest = Some(self.latest_card_versions(&gone, head.at()).await?);
                }
                let stored = latest
                    .as_ref()
                    .and_then(|latest| latest.get(card))
                    .ok_or(QueueHolesError::LastPlacementUnknown)?;
                let place = placement_from(stored, head.at())
                    .map_err(unnamed)?
                    .ok_or(QueueHolesError::LastPlacementMismatch)?;
                if place.column.is_none() {
                    return Err(QueueHolesError::LastPlacementMismatch);
                }
                (place.column, place.card_key, place.version, false)
            };
            let column = column.as_deref();
            let place = if card_on_board {
                Place::Card { column }
            } else {
                Place::GoneCard { column }
            };
            if !rules.sight.sees_place(place) {
                continue;
            }
            let mut blocked_by = Vec::new();
            let mut blocked_out_of_sight = 0;
            for blocker in &assignment.record.blocked_by {
                if sees_blocker(rules.sight, &head, blocker)? {
                    blocked_by.push(blocker.clone());
                } else {
                    blocked_out_of_sight += 1;
                }
            }
            rows.push(QueueRow {
                assignment,
                card_key,
                card_version,
                card_on_board,
                blocked_by,
                blocked_out_of_sight,
            });
            if limit.is_some_and(|limit| rows.len() > limit) {
                break;
            }
        }
        let truncated = limit.is_some_and(|limit| rows.len() > limit);
        if let Some(limit) = limit {
            rows.truncate(limit);
        }
        let next = truncated
            .then(|| rows.last())
            .flatten()
            .map(|row| QueueCursor {
                at: head.at(),
                after: row.assignment.id.clone(),
            });
        Ok(QueueRows {
            snapshot: head.at(),
            rows,
            truncated,
            next,
        })
    }
}
