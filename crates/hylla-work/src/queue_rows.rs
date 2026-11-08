//! The whole queue as one reader may see it, a row per duty, so a planner can
//! join each row to the exact card version it was read against.
//!
//! Sight bounds this read. A row on a card the reader may not see is neither
//! returned nor counted, because a count of hidden rows tells a reader about that
//! work. The pin is the board's write number, which moves with every write, seen
//! or not: it says that something was written and nothing of what.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use hylla_model::{Node, NodeId, Snapshot};
use uuid::Uuid;

use crate::assignment::{Assignment, assignment_of, card_and_duty_of};
use crate::queue::{QueueRules, sees_blocker};
use crate::queue_holes::{QueueHolesError, placement_from, unnamed};
use crate::sight::{Place, Sight};
use crate::{WorkError, WorkGraph, WorkHead, WorkNodeKind};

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

/// One duty on a named card, as an assignment read finds it.
#[derive(Debug)]
pub enum CardDuty {
    /// The row as stored, with its blockers split by what the reader may be told.
    Read {
        /// The assignment as stored.
        assignment: Box<Assignment>,
        /// Blockers the reader may be told of.
        blocked_by: Vec<NodeId>,
        /// Blockers the reader may not be told of.
        blocked_out_of_sight: usize,
        /// Blockers whose row or card could not be judged, with why, for the serve's
        /// log. Each is counted in `blocked_out_of_sight` and never named.
        blockers_unreadable: Vec<(NodeId, WorkError)>,
    },
    /// A row no decode can read. Its id is all it can say; the card it is on is one
    /// the reader sees, so naming it tells nothing new.
    Unreadable {
        /// The row's id.
        id: NodeId,
        /// Why it could not be read, for the serve's log.
        reason: WorkError,
    },
}

/// One named card, as an assignment read finds it.
#[derive(Debug)]
pub enum CardAssignments {
    /// No card by this id the reader may see. A card in a column the reader may not
    /// see reads as this too, so the answer cannot tell the two apart.
    NotFound,
    /// The card, with each duty on it in id order; empty when it has none.
    Found(Vec<CardDuty>),
}

/// The named cards' duties, all read at one pin.
#[derive(Debug)]
pub struct CardAssignmentsRead {
    /// The write this read was pinned at.
    pub snapshot: Snapshot,
    /// One answer per named card, in the order named.
    pub cards: Vec<CardAssignments>,
}

impl WorkGraph {
    /// The duties on each of `cards`, as `sight` may be told of them, at `at` or at
    /// the latest write. Writes nothing.
    ///
    /// Its cost grows with the cards named, never with the board: the rows of each
    /// card are read at the pin by the id prefix every duty on it shares, and each
    /// blocking duty's card is read by id. A later page after a write also reads, at
    /// the latest write, the named cards and each blocker's card by id in one narrow
    /// read, and the last version of any blocker card gone since.
    ///
    /// A card answers only when the reader sees it both at the pin and at the latest
    /// write, so a card turned private between pages leaves the later pages. A blocker
    /// is named on the same terms, and one whose card is gone by the latest write goes
    /// by the column that card last stood in, as the queue judges it.
    ///
    /// One row that cannot be read costs only its own duty, which is named so its
    /// holder can repair it, and the other cards still read. A blocker that cannot be
    /// read is counted out of sight and costs no card its answer.
    ///
    /// # Errors
    /// [`QueueHolesError::CursorInvalid`] for a pin past the latest write or off the
    /// committed scale; a named card whose row cannot be read; storage failure.
    pub async fn card_assignments(
        &self,
        sight: &Sight,
        cards: &[NodeId],
        at: Option<Snapshot>,
    ) -> Result<CardAssignmentsRead, QueueHolesError> {
        let latest = self.high_water().await?;
        let at = match at {
            // Every committed write sits on the scale, so a pin between two of them
            // names a board no write left.
            Some(at) if at > latest || at.value() % Snapshot::SCALE != 0 => {
                return Err(QueueHolesError::CursorInvalid);
            }
            Some(at) => at,
            None => latest,
        };
        let prefixes = cards
            .iter()
            .map(|card| {
                self.assignment_id(card, None)
                    .map(|id| id.as_str().to_owned())
            })
            .collect::<Result<Vec<String>, WorkError>>()?;
        let unique: BTreeSet<&str> = prefixes.iter().map(String::as_str).collect();
        let mut stored = Vec::new();
        // Read at the pin even on a first page: a write landing across an open read
        // would otherwise mix two boards into one answer.
        for prefix in unique {
            stored.extend(self.assignment_nodes_with_prefix_at(prefix, at).await?);
        }
        // A blocking duty's card is what says whether the reader may be told of it,
        // and the call need not have named that card. The duty's id names its card,
        // so the card is read even when the blocking row itself cannot decode.
        let mut seen: BTreeSet<NodeId> = cards.iter().cloned().collect();
        // What each blocker is judged by now: a duty's card, a card, or a question.
        let mut judged_now: BTreeSet<NodeId> = BTreeSet::new();
        for row in &stored {
            // A named card's row that cannot decode is answered as unreadable below.
            if let Ok(assignment) = crate::decode(row).and_then(assignment_of) {
                for blocker in &assignment.record.blocked_by {
                    match WorkNodeKind::of_id(blocker) {
                        Some(WorkNodeKind::Assignment) => {
                            if let Some((card, _)) = card_and_duty_of(blocker) {
                                seen.insert(card.clone());
                                judged_now.insert(card);
                            }
                        }
                        Some(WorkNodeKind::Card | WorkNodeKind::Question) => {
                            judged_now.insert(blocker.clone());
                        }
                        _ => {}
                    }
                }
            }
        }
        let seen: Vec<NodeId> = seen.into_iter().collect();
        // On a later page, where each named card and each blocker's card stands at the
        // latest write, read by id, and where a blocker card gone since last stood.
        let now = if at == latest {
            None
        } else {
            let mut ids: BTreeSet<NodeId> = cards.iter().cloned().collect();
            ids.extend(judged_now.iter().cloned());
            let now = self
                .narrow_head(Vec::new(), ids.into_iter().collect(), latest)
                .await?;
            let gone: Vec<NodeId> = judged_now
                .iter()
                .filter(|id| {
                    WorkNodeKind::of_id(id) == Some(WorkNodeKind::Card) && !now.ids_contains(id)
                })
                .cloned()
                .collect();
            let last = if gone.is_empty() {
                BTreeMap::new()
            } else {
                self.latest_card_versions(&gone, latest).await?
            };
            Some((now, last))
        };
        // A card named twice is answered twice, so each naming gets its rows.
        let on: Vec<Vec<NodeId>> = prefixes
            .iter()
            .map(|prefix| {
                stored
                    .iter()
                    .map(|row| &row.core.id)
                    .filter(|id| id.as_str().starts_with(prefix.as_str()))
                    .cloned()
                    .collect()
            })
            .collect();
        let head = self.queue_view_of(stored, &seen, at).await?;
        let visible = |head: &WorkHead, card: &NodeId| -> Result<bool, WorkError> {
            if !head.ids_contains(card) {
                return Ok(false);
            }
            let column = head.column_of(card)?;
            Ok(sight.sees_place(Place::Card {
                column: column.as_deref(),
            }))
        };
        // Sight is current, so a blocker the pin would name is named only if the
        // reader may be told of it now as well. A blocker card gone since goes by the
        // column it last stood in: one deleted from a public column was never private,
        // and one moved private first was.
        let seen_now = |now: &WorkHead,
                        last: &BTreeMap<NodeId, Node>,
                        blocker: &NodeId|
         -> Result<bool, WorkError> {
            let card = match WorkNodeKind::of_id(blocker) {
                Some(WorkNodeKind::Assignment) => match card_and_duty_of(blocker) {
                    Some((card, _)) => card,
                    None => return Ok(false),
                },
                Some(WorkNodeKind::Card) => blocker.clone(),
                // A question blocker deleted between pages is counted out of sight instead
                // of named by where its card last stood; card
                // card-assignments-edges-2026-11-08 (item 5).
                Some(WorkNodeKind::Question) => return sees_blocker(sight, now, blocker),
                _ => return Ok(false),
            };
            if now.ids_contains(&card) {
                let column = now.column_of(&card)?;
                return Ok(sight.sees_place(Place::Card {
                    column: column.as_deref(),
                }));
            }
            let column = last
                .get(&card)
                .map(crate::decode)
                .transpose()?
                .and_then(|node| node.column);
            Ok(sight.sees_place(Place::GoneCard {
                column: column.as_deref(),
            }))
        };
        let mut answers = Vec::with_capacity(cards.len());
        for (card, mut ids) in cards.iter().zip(on) {
            // Sight is current, so the reader must see the card both at the pin and
            // now. One gone since cannot prove it did not go private first, so it
            // reads as not found too.
            let now_visible = match &now {
                Some((now, _)) => visible(now, card)?,
                None => true,
            };
            if !now_visible || !visible(&head, card)? {
                answers.push(CardAssignments::NotFound);
                continue;
            }
            ids.sort();
            ids.dedup();
            let mut duties = Vec::with_capacity(ids.len());
            for id in ids {
                let assignment = match head.node(&id).and_then(assignment_of) {
                    Ok(assignment) => assignment,
                    Err(reason) => {
                        duties.push(CardDuty::Unreadable { id, reason });
                        continue;
                    }
                };
                let mut blocked_by = Vec::new();
                let mut blocked_out_of_sight = 0;
                let mut blockers_unreadable = Vec::new();
                for blocker in &assignment.record.blocked_by {
                    let named = sees_blocker(sight, &head, blocker).and_then(|at_pin| match &now {
                        Some((now, last)) if at_pin => seen_now(now, last, blocker),
                        _ => Ok(at_pin),
                    });
                    match named {
                        Ok(true) => blocked_by.push(blocker.clone()),
                        Ok(false) => blocked_out_of_sight += 1,
                        // A blocker may sit on any card, so one whose row or card cannot
                        // be read cannot prove the reader may be told of it. It is
                        // counted, never named, and costs this card nothing; the error
                        // goes to the serve's log so its holder can repair it.
                        Err(reason) => {
                            blocked_out_of_sight += 1;
                            blockers_unreadable.push((blocker.clone(), reason));
                        }
                    }
                }
                duties.push(CardDuty::Read {
                    assignment: Box::new(assignment),
                    blocked_by,
                    blocked_out_of_sight,
                    blockers_unreadable,
                });
            }
            answers.push(CardAssignments::Found(duties));
        }
        Ok(CardAssignmentsRead {
            snapshot: at,
            cards: answers,
        })
    }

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
