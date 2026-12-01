//! A card's duties as a card read returns them: for each, who answers for it,
//! who holds it, its state, what it waits on, and whether an agent it named
//! has ended, read from the assignment rows as they are stored.
//!
//! Sight bounds this read as it bounds the queue's. A reader who may not see
//! the card gets no duty and no count. A blocker the reader may not be told of
//! is counted, never named.

use std::collections::HashMap;

use futures::TryStreamExt;
use hylla_model::{Edge, Node, NodeId, Snapshot};
use hylla_settings::BoardNames;

use crate::assignment::{HolderEnded, assignment_of, card_and_duty_of, is_duty_edge_to_its_card};
use crate::queue::sees_blocker_past_unreadable;
use crate::sight::Subject;
use crate::{Sight, WorkEdgeKind, WorkError, WorkGraph, decode};

/// Each card of `cards`, in that order, with the duty rows among `rows` that
/// sit on it. A row on no card of `cards` is dropped; a card named twice gets
/// its rows at its first place.
fn duties_by_card(cards: &[NodeId], rows: Vec<Node>) -> Vec<(NodeId, Vec<Node>)> {
    let mut place: HashMap<&NodeId, usize> = HashMap::with_capacity(cards.len());
    for (index, card) in cards.iter().enumerate() {
        place.entry(card).or_insert(index);
    }
    let mut groups: Vec<(NodeId, Vec<Node>)> = cards
        .iter()
        .map(|card| (card.clone(), Vec::new()))
        .collect();
    for row in rows {
        if let Some((card, _)) = card_and_duty_of(&row.core.id)
            && let Some(&index) = place.get(&card)
        {
            groups[index].1.push(row);
        }
    }
    groups
}

/// One duty on a card, as a card read shows it. Its blockers and their count
/// mirror the queue's row for the same duty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardDuty {
    /// Which duty, where one card holds several; `None` for the card's one.
    pub duty: Option<String>,
    /// Who answers for it, by current name; `None` while no one does.
    pub owner: Option<String>,
    /// Who holds it and does the work, by current name; `None` while it is
    /// unstaffed.
    pub assignee: Option<String>,
    /// Its state, one the board's queue declares.
    pub state: String,
    /// What it waits on that the reader may be told of, as the queue's row
    /// names it.
    pub blocked_by: Vec<NodeId>,
    /// What it waits on that the reader may not be told of: private, no
    /// longer on the board, or one whose own row or card's row cannot be
    /// read. The queue's row counts the private and the gone the same.
    pub blocked_out_of_sight: usize,
    /// That an agent it named as owner or assignee has ended, and who was
    /// told, as stored; `None` when none has.
    pub holder_ended: Option<HolderEnded>,
}

/// A card's duties as one read returns them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CardDuties {
    /// The duties that could be read, in duty order with the card's one first.
    pub duties: Vec<CardDuty>,
    /// How many of the card's duty rows could not be read and are left out.
    /// The card still opens; the reader is told the number.
    pub unreadable: usize,
}

impl WorkGraph {
    /// The duties on `card` at `at`, as `sight` may see them. Nothing, and no
    /// count, when the reader may not see the card or the card is not on the
    /// board at `at`. Writes nothing.
    ///
    /// A duty row that cannot be read does not fail the read: it is left out
    /// and counted in [`CardDuties::unreadable`]. A blocker whose own row, or
    /// whose card's row, cannot be read, on this card or another, is counted
    /// out of sight and never named.
    ///
    /// The rows are read by the card's own id range, which reads what is open
    /// now, so the read costs this card's duties and none of the board's
    /// others. When a write landed after `at`, they are read at `at` instead,
    /// by a scan of every duty on the board: that keeps the card and its duties
    /// at one pin. That scan's cost grows with the board.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn card_duties_at(
        &self,
        card: &NodeId,
        at: Snapshot,
        sight: &Sight,
        names: &BoardNames,
    ) -> Result<CardDuties, WorkError> {
        let open_now = if self.high_water().await? == at {
            let rows = self.assignment_nodes_on(card).await?;
            // A write between the mark and the range read moves the mark.
            (self.high_water().await? == at).then_some(rows)
        } else {
            None
        };
        let rows: Vec<Node> = match open_now {
            Some(rows) => rows,
            None => self.assignment_nodes_on_at(card, at).await?,
        };
        let mut seen = self
            .duties_seen(vec![(card.clone(), rows)], at, sight, names)
            .await?;
        Ok(seen.pop().unwrap_or_default())
    }

    /// The duties on each of `cards` at `at`, in the order given, each as
    /// [`card_duties_at`](Self::card_duties_at) reads it for one card.
    ///
    /// A duty's id starts with its card's, so each card's open duties are one
    /// seek on that id range. That range reads what is open now: at the
    /// board's last write it is the whole read. At an older pin the ids it
    /// gives are joined with the duties whose `duty_of` edge into the cards is
    /// open at the pin, one seek on each card's id, and the rows of those ids
    /// are read at the pin. A duty an older build wrote has no edge, and the
    /// id range still finds it. The cost grows with these cards' duties and
    /// never with the board's.
    ///
    /// # Errors
    /// Storage failure.
    pub(crate) async fn card_duties_of_at(
        &self,
        cards: &[NodeId],
        at: Snapshot,
        sight: &Sight,
        names: &BoardNames,
    ) -> Result<Vec<CardDuties>, WorkError> {
        if cards.is_empty() {
            return Ok(Vec::new());
        }
        let at_mark = self.high_water().await? == at;
        let mut open_now: Vec<Node> = Vec::new();
        for card in cards {
            open_now.extend(self.assignment_nodes_on(card).await?);
        }
        // A write between the mark and the range reads moves the mark.
        let rows: Vec<Node> = if at_mark && self.high_water().await? == at {
            open_now
        } else {
            let edges: Vec<Edge> = self
                .storage
                .edges_by_ids_at(
                    &self.scope,
                    cards,
                    true,
                    &[WorkEdgeKind::DutyOf.as_str().to_owned()],
                    at,
                )
                .try_collect()
                .await?;
            let mut ids: Vec<NodeId> = open_now
                .into_iter()
                .map(|row| row.core.id)
                .chain(
                    edges
                        .into_iter()
                        .filter(is_duty_edge_to_its_card)
                        .map(|edge| edge.from),
                )
                .collect();
            ids.sort();
            ids.dedup();
            if ids.is_empty() {
                Vec::new()
            } else {
                self.storage
                    .nodes_by_ids_at(&self.scope, &ids, at)
                    .try_collect()
                    .await?
            }
        };
        self.duties_seen(duties_by_card(cards, rows), at, sight, names)
            .await
    }

    /// The duties on each of `cards` at `at`, in the order given, each as
    /// [`card_duties_at`](Self::card_duties_at) reads it for one card.
    ///
    /// It reads every duty row open at `at` in one scan and keeps those on
    /// `cards`, so a read of most of the board's cards pays one read for the
    /// duties, never one seek a card. A duty an older build wrote with no
    /// edge to its card is found by its id, as the scan finds every row.
    ///
    /// # Errors
    /// Storage failure.
    pub(crate) async fn board_duties_at(
        &self,
        cards: &[NodeId],
        at: Snapshot,
        sight: &Sight,
        names: &BoardNames,
    ) -> Result<Vec<CardDuties>, WorkError> {
        if cards.is_empty() {
            return Ok(Vec::new());
        }
        let rows = self.assignment_nodes_at(at).await?;
        self.duties_seen(duties_by_card(cards, rows), at, sight, names)
            .await
    }

    /// The duties each card's rows hold, as `sight` may see them, in the order
    /// given. One head, narrowed to every card and blocker named, judges them
    /// all.
    async fn duties_seen(
        &self,
        groups: Vec<(NodeId, Vec<Node>)>,
        at: Snapshot,
        sight: &Sight,
        names: &BoardNames,
    ) -> Result<Vec<CardDuties>, WorkError> {
        let mut parsed = Vec::with_capacity(groups.len());
        let mut facts = Vec::new();
        let mut all_rows = Vec::new();
        for (card, mut rows) in groups {
            // No duty reads the same to every reader, so nothing more is read.
            if rows.is_empty() {
                parsed.push((card, Vec::new(), 0, false));
                continue;
            }
            rows.sort_by(|a, b| a.core.id.cmp(&b.core.id));
            let duties: Vec<_> = rows
                .iter()
                .filter_map(|row| decode(row).and_then(assignment_of).ok())
                .collect();
            // Counted only once the card is seen, so the count tells a reader
            // nothing of a card hidden from them.
            let unreadable = rows.len() - duties.len();
            facts.push(card.clone());
            for duty in &duties {
                for blocker in &duty.record.blocked_by {
                    facts.push(blocker.clone());
                    // An assignment blocker is judged by its card's column.
                    if let Some((on, _)) = card_and_duty_of(blocker) {
                        facts.push(on);
                    }
                }
            }
            all_rows.extend(rows);
            parsed.push((card, duties, unreadable, true));
        }
        if all_rows.is_empty() {
            return Ok(parsed.iter().map(|_| CardDuties::default()).collect());
        }
        facts.sort();
        facts.dedup();
        let head = self.narrow_head(all_rows, facts, at).await?;
        let current = |name: Option<String>| name.map(|n| names.current(&n).to_owned());
        let mut out = Vec::with_capacity(parsed.len());
        for (card, duties, unreadable, read) in parsed {
            if !read
                || !head.ids_contains(&card)
                || !sight.sees(&head, None, Subject::Card(&card))?
            {
                out.push(CardDuties::default());
                continue;
            }
            let mut shown = Vec::with_capacity(duties.len());
            for duty in duties {
                let record = duty.record;
                let mut blocked_by = Vec::new();
                let mut blocked_out_of_sight = 0;
                for blocker in record.blocked_by {
                    if sees_blocker_past_unreadable(sight, &head, &blocker)? {
                        blocked_by.push(blocker);
                    } else {
                        blocked_out_of_sight += 1;
                    }
                }
                shown.push(CardDuty {
                    duty: record.duty,
                    owner: current(record.owner),
                    assignee: current(record.assignee),
                    state: record.state,
                    blocked_by,
                    blocked_out_of_sight,
                    holder_ended: record.holder_ended,
                });
            }
            out.push(CardDuties {
                duties: shown,
                unreadable,
            });
        }
        Ok(out)
    }
}
