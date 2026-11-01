//! Read-only queue defects, with external observations kept distinct from stored facts.

use std::collections::{BTreeMap, BTreeSet};

use futures::TryStreamExt;
use hylla_model::{Node, NodeId, NodeQuery, Snapshot, SnapshotPredicate};
use hylla_settings::QueueStateMeans;
use serde::Serialize;
use time::OffsetDateTime;

use crate::assignment::{Assignment, assignment_of};
use crate::head::WorkHead;
use crate::queue::QueueRules;
use crate::sight::{Place, Sight, Subject};
use crate::{Author, ReceiptStage, WorkEdgeKind, WorkError, WorkGraph, WorkNodeKind};

/// The precise defect, not a proposed dispatch or mutation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HoleState {
    Unassigned,
    Unowned,
    Unstaffed,
    NoRank,
    RankTied,
    CardGone,
    UndeclaredState,
    Gone,
    Quiet,
    NoSignal,
    NotStarted,
    /// Its assignee means the name the queue writes as, so no line can reach it.
    QueueName,
}

/// The fact a finding depends on. No body text is interpreted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HoleSource {
    Column,
    FirstAuthor,
    Assignment,
    LastPlacement {
        card: NodeId,
        version: uuid::Uuid,
        closed_at: Snapshot,
    },
    HolderObservation,
    Pending {
        item: NodeId,
    },
    Signal {
        node: NodeId,
    },
    NoActualSignal {
        offer: NodeId,
    },
    Offer {
        line: NodeId,
    },
}

/// One reason to escalate; overlapping reasons remain separate rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueueHole {
    pub state: HoleState,
    pub card_key: String,
    pub assignment_id: Option<NodeId>,
    pub duty: Option<String>,
    pub owner: Option<String>,
    pub assignee: Option<String>,
    pub source: HoleSource,
    /// Time of the source event, absent for structural facts and holder probes.
    pub source_at: Option<String>,
    pub observed_at: String,
    pub escalate_to: String,
}

/// Missing evidence is not an assertion that the session is healthy or gone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnknownEvidence {
    pub card_key: String,
    pub assignment_id: NodeId,
    pub observation: MissingObservation,
    pub observed_at: String,
    pub escalate_to: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingObservation {
    Holder,
    ActualWriteOrAck,
    PendingReceived,
}

/// Why a row is hidden from the reader yet still owes a close.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HiddenRowKind {
    /// Its card is no longer on the board, and nothing left says the reader may
    /// see the column that card last stood in.
    CardGoneOutOfSight,
}

/// A row the reader may not see that nothing else could end. It carries no key,
/// duty, assignee, note or title, because an assignment's id embeds its card's key,
/// and only this type's fields can reach a reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HiddenRow {
    pub kind: HiddenRowKind,
    /// The row's current version: a random id that says nothing of the row, moves
    /// with every write of it, and is what [`WorkGraph::close_hidden_row`] takes.
    pub close_handle: uuid::Uuid,
    pub observed_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueueHoles {
    pub snapshot: Snapshot,
    pub rows: Vec<QueueHole>,
    pub unknown_evidence: Vec<UnknownEvidence>,
    /// Each row on a gone card out of the reader's sight, by handle, so their order
    /// says nothing of their keys. This is for the queue's holder: a surface shows it
    /// to no one else.
    pub hidden: Vec<HiddenRow>,
}

/// An observation must be performed for this read, not inferred from a lease.
#[derive(Debug, Clone)]
pub enum Observed<T> {
    Known(T),
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolderStatus {
    Present,
    Absent,
}

/// A real write or ACK, not a session's last-seen time.
#[derive(Debug, Clone)]
pub struct ActualSignal {
    pub at: OffsetDateTime,
    pub node: NodeId,
}

/// The producer must exclude items with a Received receipt for this recipient.
#[derive(Debug, Clone)]
pub struct UnreceivedItem {
    pub item: NodeId,
    pub sent_at: OffsetDateTime,
}

/// Supplied only after current visibility has been checked for the assignment.
/// Unknown is required when a read fails or its producer is not integrated.
#[derive(Debug, Clone)]
pub struct HoleEvidence {
    /// Stored signals and receipts must be read at the supplied head's pin.
    /// Absent only when both stored-evidence producers return Unknown.
    pub read_at: Option<Snapshot>,
    pub holder: Observed<HolderStatus>,
    pub last_write_or_ack: Observed<Option<ActualSignal>>,
    pub pending: Observed<Vec<UnreceivedItem>>,
}

impl Default for HoleEvidence {
    fn default() -> Self {
        Self {
            read_at: None,
            holder: Observed::Unknown,
            last_write_or_ack: Observed::Unknown,
            pending: Observed::Unknown,
        }
    }
}

/// Historical placement must come from the last committed placement before
/// deletion, not from an assignment author or an old privacy declaration.
#[derive(Debug, Clone)]
pub struct LastCardPlacement {
    pub card: NodeId,
    pub card_key: String,
    pub column: Option<String>,
    pub version: uuid::Uuid,
    pub closed_at: Snapshot,
    pub read_at: Snapshot,
}

#[derive(Debug, thiserror::Error)]
pub enum QueueHolesError {
    #[error("settings `board.queue` is absent")]
    QueueAbsent,
    #[error("queue holes cannot authorize a deleted card without its last placement")]
    LastPlacementUnknown,
    #[error(
        "queue holes received placement not matching the card's stored history at this snapshot"
    )]
    LastPlacementMismatch,
    #[error("queue holes evidence belongs to a different snapshot")]
    EvidenceSnapshotMismatch,
    #[error("queue holes received a timestamp after the observation time")]
    FutureEvidence,
    #[error("a stored queue row is malformed, so this read answers nothing; its id is in the log")]
    MalformedRow,
    #[error("this cursor is not one a read of the queue gave")]
    CursorInvalid,
    #[error(transparent)]
    Work(#[from] WorkError),
}

/// A row that fails to decode cannot say where it stands, so nothing proves the
/// reader may see it, and an assignment's id carries its card's key. The read
/// still fails loud; the id goes to the serve's log and never to the reader.
pub(crate) fn unnamed(error: WorkError) -> QueueHolesError {
    eprintln!("queue read refused: {error}");
    QueueHolesError::MalformedRow
}

fn timestamp(at: OffsetDateTime) -> Result<String, QueueHolesError> {
    at.format(&time::format_description::well_known::Rfc3339)
        .map_err(|e| {
            WorkError::Clock {
                reason: e.to_string(),
            }
            .into()
        })
}

fn row(
    state: HoleState,
    key: &str,
    assignment: Option<&Assignment>,
    rules: QueueRules<'_>,
    at: &str,
    source: HoleSource,
) -> QueueHole {
    let record = assignment.map(|a| &a.record);
    let owner = record
        .and_then(|r| r.owner.as_deref())
        .map(|name| rules.names.current(name).to_owned());
    QueueHole {
        state,
        card_key: key.to_owned(),
        assignment_id: assignment.map(|a| a.id.clone()),
        duty: record.and_then(|r| r.duty.clone()),
        assignee: record
            .and_then(|r| r.assignee.as_deref())
            .map(|name| rules.names.current(name).to_owned()),
        escalate_to: owner
            .clone()
            .unwrap_or_else(|| rules.names.current(&rules.queue.holds_by).to_owned()),
        owner,
        source_at: if source == HoleSource::Assignment {
            record.map(|r| r.at.clone())
        } else {
            None
        },
        source,
        observed_at: at.to_owned(),
    }
}

/// Each card's first and latest stored row in `history`.
type CardRows<'a> = (BTreeMap<NodeId, &'a Node>, BTreeMap<NodeId, &'a Node>);

fn first_and_latest(history: &[Node]) -> CardRows<'_> {
    let mut first = BTreeMap::<NodeId, &Node>::new();
    let mut last = BTreeMap::<NodeId, &Node>::new();
    for row in history {
        let id = &row.core.id;
        if first
            .get(id)
            .is_none_or(|old| old.version.version_start > row.version.version_start)
        {
            first.insert(id.clone(), row);
        }
        if last
            .get(id)
            .is_none_or(|old| old.version.version_start < row.version.version_start)
        {
            last.insert(id.clone(), row);
        }
    }
    (first, last)
}

/// Where a deleted card last stood, from its last stored row. `None` while that
/// row has not closed by `at`, since an open row says nothing about a deletion.
pub(crate) fn placement_from(
    stored: &Node,
    at: Snapshot,
) -> Result<Option<LastCardPlacement>, WorkError> {
    let node = crate::decode(stored)?;
    let Some(closed_at) = stored.version.version_end.filter(|end| *end <= at) else {
        return Ok(None);
    };
    Ok(Some(LastCardPlacement {
        card: stored.core.id.clone(),
        card_key: stored.core.name.as_str().to_owned(),
        column: node.column,
        version: node.uuid,
        closed_at,
        read_at: at,
    }))
}

fn rfc3339(raw: Option<&str>) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(raw?, &time::format_description::well_known::Rfc3339).ok()
}

/// The newest proof of life by a session going by `names`, each proof authorized
/// on its own card: a comment it wrote, or a Received receipt it gave. Delivered
/// and Pushed prove only that something reached it. A card or assignment row is
/// excluded because its time can be another writer's.
///
/// A fresh proof is known. Nothing fresh is Unknown, never "no signal": the
/// stored facts are not a complete list of what a session does, so their silence
/// cannot say it did nothing.
///
/// # Errors
/// A malformed row.
pub fn fresh_signal(
    head: &WorkHead,
    names: &[String],
    sight: &Sight,
    now: OffsetDateTime,
    quiet: time::Duration,
) -> Result<Observed<Option<ActualSignal>>, WorkError> {
    let mine = |name: &str| names.iter().any(|n| n == name);
    let mut newest: Option<ActualSignal> = None;
    let mut keep = |at: OffsetDateTime, node: &NodeId| {
        if newest.as_ref().is_none_or(|signal| signal.at < at) {
            newest = Some(ActualSignal {
                at,
                node: node.clone(),
            });
        }
    };
    for id in head.ids_of(WorkNodeKind::Comment) {
        let comment = head.node_ref(&id)?;
        if mine(comment.author.as_str())
            && let Some(at) = rfc3339(comment.sent_at.as_deref())
            && sight.sees(head, None, Subject::Entry(&id))?
        {
            keep(at, &id);
        }
    }
    for id in head.ids_of(WorkNodeKind::Receipt) {
        for edge in head.edges_from(&id)? {
            if edge.kind != WorkEdgeKind::ReceiptOf || !head.ids_contains(&edge.to) {
                continue;
            }
            let receipt = crate::receipt_from(&edge.to, head.node(&id)?)?;
            if receipt.stage != ReceiptStage::Received || !mine(&receipt.to) {
                continue;
            }
            let subject = if WorkNodeKind::of_id(&edge.to) == Some(WorkNodeKind::Card) {
                Subject::Card(&edge.to)
            } else {
                Subject::Entry(&edge.to)
            };
            if let Some(at) = rfc3339(Some(&receipt.at))
                && sight.sees(head, None, subject)?
            {
                keep(at, &id);
            }
        }
    }
    Ok(match newest {
        Some(signal) if now - signal.at < quiet => Observed::Known(Some(signal)),
        _ => Observed::Unknown,
    })
}

impl WorkGraph {
    /// Every version of every card a read pinned at `at` could know of.
    pub(crate) async fn card_history(&self, at: Snapshot) -> Result<Vec<Node>, WorkError> {
        Ok(self
            .storage
            .nodes(NodeQuery {
                scope: Some(self.scope.clone()),
                kinds: vec![WorkNodeKind::Card.as_str().into()],
                snapshot: Some(SnapshotPredicate::AtOrAfter(Snapshot::committed(0)?)),
                ..NodeQuery::default()
            })
            .try_filter(|row| std::future::ready(row.version.version_start <= at))
            .try_collect()
            .await?)
    }

    /// Where the card `id` last stood, when it is no longer on the board. `None` for
    /// a card still on it, or one never written.
    ///
    /// # Errors
    /// A malformed row or storage failure.
    pub async fn gone_card_place(
        &self,
        id: &NodeId,
    ) -> Result<Option<LastCardPlacement>, WorkError> {
        let at = self.high_water().await?;
        let history = self.card_history(at).await?;
        let (_, latest) = first_and_latest(&history);
        latest
            .get(id)
            .map(|stored| placement_from(stored, at))
            .transpose()
            .map(Option::flatten)
    }

    /// Of `cards`, those gone from the board at `head`'s pin that `rules`'s sight may not
    /// see where they last stood. A card with no last column proves nothing, so it counts.
    /// This reads every card's history, so a read naming no gone card pays nothing.
    ///
    /// # Errors
    /// A malformed card row or storage failure.
    pub(crate) async fn cards_gone_out_of_sight<'c>(
        &self,
        head: &WorkHead,
        cards: impl IntoIterator<Item = &'c NodeId>,
        rules: QueueRules<'_>,
    ) -> Result<BTreeSet<NodeId>, WorkError> {
        let gone: BTreeSet<&NodeId> = cards
            .into_iter()
            .filter(|card| !head.ids_contains(card))
            .collect();
        if gone.is_empty() {
            return Ok(BTreeSet::new());
        }
        let history = self.card_history(head.at()).await?;
        let (_, latest) = first_and_latest(&history);
        let mut hidden = BTreeSet::new();
        for card in gone {
            let column = latest
                .get(card)
                .map(|stored| crate::decode(stored))
                .transpose()?
                .and_then(|node| node.column);
            if !rules.sight.sees_place(Place::GoneCard {
                column: column.as_deref(),
            }) {
                hidden.insert(card.clone());
            }
        }
        Ok(hidden)
    }

    /// Every visible structural hole and observed escalation reason, without a
    /// cap. `last_placement` authorizes deleted cards against the CURRENT Sight,
    /// where a column since removed proves nothing and its row is left out of
    /// `rows` and named in `hidden` by its handle alone.
    /// `evidence` must perform a new read-only holder observation and read actual
    /// write/ACK and Received facts; it is never called for hidden work.
    ///
    /// No reservation, ACK, dispatch, lease renewal or repair occurs here.
    /// Evidence integration is explicit: an unavailable producer returns Unknown.
    /// The holder producer needs a new read-only observation helper, not a lease
    /// or last-seen lookup. Signal and pending producers must use the supplied
    /// head, resolve the assignee's current aliases, and inspect actual writes,
    /// ACKs and Received receipts without writing any receipt. A last-placement
    /// producer must supply the last card revision closed at this read's pin;
    /// its identity, key, column and closure are checked against stored history.
    /// Missing historical edge placement refuses instead of assuming public.
    ///
    /// # Errors
    /// [`QueueHolesError`], with nothing written.
    pub async fn queue_holes(
        &self,
        rules: Option<QueueRules<'_>>,
        developer: &Author,
        now: OffsetDateTime,
        last_placement: impl FnMut(
            &NodeId,
            Snapshot,
        ) -> Result<Option<LastCardPlacement>, QueueHolesError>,
        evidence: impl FnMut(&Assignment, &WorkHead) -> Result<HoleEvidence, QueueHolesError>,
    ) -> Result<QueueHoles, QueueHolesError> {
        let rules = rules.ok_or(QueueHolesError::QueueAbsent)?;
        // A whole head stays: `evidence` is handed one, and the unassigned check walks every card.
        let head = self.head().await?;
        let history = self.card_history(head.at()).await?;
        holes_at(
            &head,
            &history,
            rules,
            developer,
            now,
            last_placement,
            evidence,
        )
    }

    /// [`queue_holes`](Self::queue_holes) as a served tool calls it: placement
    /// comes from the stored history itself, and `evidence` is told the
    /// observation time.
    ///
    /// The clock runs after the head is read, so a write landing during this
    /// read cannot carry a time later than the observation.
    ///
    /// # Errors
    /// [`QueueHolesError`], with nothing written.
    pub async fn board_holes(
        &self,
        rules: Option<QueueRules<'_>>,
        developer: &Author,
        clock: impl FnOnce() -> OffsetDateTime,
        mut evidence: impl FnMut(
            &Assignment,
            &WorkHead,
            OffsetDateTime,
        ) -> Result<HoleEvidence, QueueHolesError>,
    ) -> Result<QueueHoles, QueueHolesError> {
        let rules = rules.ok_or(QueueHolesError::QueueAbsent)?;
        // A whole head stays: the unassigned check walks every card, and proof of life
        // walks every comment and receipt, since no index leads with who wrote them.
        let head = self.head().await?;
        let now = clock();
        let history = self.card_history(head.at()).await?;
        let (_, latest) = first_and_latest(&history);
        holes_at(
            &head,
            &history,
            rules,
            developer,
            now,
            |card, at| {
                Ok(latest
                    .get(card)
                    .map(|stored| placement_from(stored, at))
                    .transpose()
                    .map_err(unnamed)?
                    .flatten())
            },
            |assignment, head| evidence(assignment, head, now),
        )
    }
}

#[cfg(test)]
mod pin_tests {
    use super::*;

    /// A version written after the pin is no part of a read at that pin.
    #[tokio::test]
    async fn a_cards_history_stops_at_its_pin() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut cascade = hylla_config::Cascade::new();
        for definition in [
            hylla_config::STORAGE_WRITE_DEFAULTS_TOML,
            hylla_config::WORK_LIMITS_DEFAULTS_TOML,
        ] {
            cascade.push(hylla_config::Layer::defaults(definition).expect("definition"));
        }
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let work = WorkGraph::open_at(&path, &cascade).await.expect("open");
        let author = Author::new("orch").expect("author");
        let card = work
            .create_card(
                crate::NewCard {
                    key: "pinned".to_owned(),
                    author: author.clone(),
                    title: "Pinned".to_owned(),
                    column: "ready".to_owned(),
                    body: "body".to_owned(),
                    to: Vec::new(),
                },
                &crate::DeclaredColumns::new(["ready"]).expect("columns"),
            )
            .await
            .expect("card");
        let pin = work.high_water().await.expect("mark");
        work.revise(&card, author, "later").await.expect("revised");
        let later = work.high_water().await.expect("mark");

        let at_pin = work.card_history(pin).await.expect("read");
        assert_eq!(at_pin.len(), 1, "{at_pin:?}");
        assert!(at_pin[0].version.version_start <= pin, "{at_pin:?}");
        assert_eq!(
            work.card_history(later).await.expect("read").len(),
            2,
            "the control: both versions are there to leave out"
        );
    }
}

/// History is bounded by the same pin as `head`; later edits and deletions
/// cannot change the identity or first author of a card in this read.
fn holes_at(
    head: &WorkHead,
    history: &[Node],
    rules: QueueRules<'_>,
    developer: &Author,
    now: OffsetDateTime,
    mut last_placement: impl FnMut(
        &NodeId,
        Snapshot,
    ) -> Result<Option<LastCardPlacement>, QueueHolesError>,
    mut evidence: impl FnMut(&Assignment, &WorkHead) -> Result<HoleEvidence, QueueHolesError>,
) -> Result<QueueHoles, QueueHolesError> {
    let at = timestamp(now)?;
    let (first, last) = first_and_latest(history);
    let mut result = QueueHoles {
        snapshot: head.at(),
        rows: Vec::new(),
        unknown_evidence: Vec::new(),
        hidden: Vec::new(),
    };
    let mut assigned = BTreeSet::new();
    let mut visible = Vec::new();
    for id in head.ids_of(WorkNodeKind::Assignment) {
        let assignment = head.node(&id).and_then(assignment_of).map_err(unnamed)?;
        let card = &assignment.record.card;
        let gone = !head.ids_contains(card);
        let declared = rules.queue.state(&assignment.record.state);
        if gone && declared.is_some_and(|s| s.means == QueueStateMeans::Finished) {
            // Finished deleted work owes no historical authorization.
            continue;
        }
        let historical = if gone {
            let place =
                last_placement(card, head.at())?.ok_or(QueueHolesError::LastPlacementUnknown)?;
            let stored = last
                .get(card)
                .ok_or(QueueHolesError::LastPlacementUnknown)?;
            let node = crate::decode(stored).map_err(unnamed)?;
            let closed = stored
                .version
                .version_end
                .filter(|end| *end <= head.at())
                .ok_or(QueueHolesError::LastPlacementMismatch)?;
            // A supplied public column is never authorization on its own.
            // Run-card placement also needs historical edge support.
            if place.card != *card
                || place.read_at != head.at()
                || place.version != node.uuid
                || place.closed_at != closed
                || place.card_key != stored.core.name.as_str()
                || place.column != node.column
                || node.column.is_none()
            {
                return Err(QueueHolesError::LastPlacementMismatch);
            }
            Some(place)
        } else {
            None
        };
        let column = match &historical {
            Some(place) => place.column.clone(),
            None => head.column_of(card).map_err(unnamed)?,
        };
        let place = if gone {
            Place::GoneCard {
                column: column.as_deref(),
            }
        } else {
            Place::Card {
                column: column.as_deref(),
            }
        };
        if !rules.sight.sees_place(place) {
            if gone {
                result.hidden.push(HiddenRow {
                    kind: HiddenRowKind::CardGoneOutOfSight,
                    close_handle: assignment.version,
                    observed_at: at.clone(),
                });
            }
            continue;
        }
        assigned.insert(card.clone());
        let key = match &historical {
            Some(place) => place.card_key.clone(),
            None => head.key(card)?.to_owned(),
        };
        if let Some(place) = historical {
            result.rows.push(row(
                HoleState::CardGone,
                &key,
                Some(&assignment),
                rules,
                &at,
                HoleSource::LastPlacement {
                    card: place.card,
                    version: place.version,
                    closed_at: place.closed_at,
                },
            ));
            continue;
        }
        if declared.is_none() {
            result.rows.push(row(
                HoleState::UndeclaredState,
                &key,
                Some(&assignment),
                rules,
                &at,
                HoleSource::Assignment,
            ));
        }
        if declared.is_some_and(|s| s.means == QueueStateMeans::Finished) {
            continue;
        }
        let eligible = !head.node(card)?.archived
            && column
                .as_ref()
                .is_some_and(|c| rules.queue.eligible_columns.contains(c));
        for (missing, state) in [
            (assignment.record.owner.is_none(), HoleState::Unowned),
            (assignment.record.assignee.is_none(), HoleState::Unstaffed),
            (assignment.record.rank.is_none(), HoleState::NoRank),
            (
                assignment
                    .record
                    .assignee
                    .as_deref()
                    .is_some_and(|name| rules.is_queue_name(name)),
                HoleState::QueueName,
            ),
        ] {
            if missing {
                result.rows.push(row(
                    state,
                    &key,
                    Some(&assignment),
                    rules,
                    &at,
                    HoleSource::Assignment,
                ));
            }
        }
        visible.push((assignment, key, eligible));
    }
    for card in head.ids_of(WorkNodeKind::Card) {
        let column = head.column_of(&card).map_err(unnamed)?;
        if !rules.sight.sees_place(Place::Card {
            column: column.as_deref(),
        }) || assigned.contains(&card)
        {
            continue;
        }
        let node = head.node(&card)?;
        if node.archived {
            continue;
        }
        let eligible = column
            .as_ref()
            .is_some_and(|c| rules.queue.eligible_columns.contains(c));
        let source = if eligible {
            Some(HoleSource::Column)
        } else if rules.names.current(
            crate::decode(first.get(&card).ok_or_else(|| WorkError::Corrupt {
                id: card.clone(),
                reason: "card has no first version at captured head".to_owned(),
            })?)?
            .author
            .as_str(),
        ) == rules.names.current(developer.as_str())
        {
            Some(HoleSource::FirstAuthor)
        } else {
            None
        };
        if let Some(source) = source {
            result.rows.push(row(
                HoleState::Unassigned,
                head.key(&card)?,
                None,
                rules,
                &at,
                source,
            ));
        }
    }
    let mut ranks: BTreeMap<(String, u32), Vec<usize>> = BTreeMap::new();
    for (i, (assignment, _, eligible)) in visible.iter().enumerate() {
        if *eligible
            && let (Some(who), Some(rank)) = (&assignment.record.assignee, assignment.record.rank)
        {
            ranks
                .entry((rules.names.current(who).to_owned(), rank))
                .or_default()
                .push(i);
        }
    }
    for ties in ranks.values().filter(|ties| ties.len() > 1) {
        for i in ties {
            let (assignment, key, _) = &visible[*i];
            result.rows.push(row(
                HoleState::RankTied,
                key,
                Some(assignment),
                rules,
                &at,
                HoleSource::Assignment,
            ));
        }
    }
    let quiet = time::Duration::seconds(i64::from(rules.queue.quiet_seconds));
    // Session evidence is read only for work a session could be on now: a duty in
    // a column nothing is handed out of owes no live session.
    for (assignment, key, eligible) in &visible {
        if !eligible || assignment.record.assignee.is_none() {
            continue;
        }
        let facts = evidence(assignment, head)?;
        if (matches!(&facts.last_write_or_ack, Observed::Known(_))
            || matches!(&facts.pending, Observed::Known(_)))
            && facts.read_at != Some(head.at())
        {
            return Err(QueueHolesError::EvidenceSnapshotMismatch);
        }
        let mut missing = Vec::new();
        // Quiet and no-signal speak of a session that holds its name. A free
        // name is already `gone`, and an unobserved one says nothing.
        let held = matches!(&facts.holder, Observed::Known(HolderStatus::Present));
        match facts.holder {
            Observed::Known(HolderStatus::Absent) => result.rows.push(row(
                HoleState::Gone,
                key,
                Some(assignment),
                rules,
                &at,
                HoleSource::HolderObservation,
            )),
            Observed::Known(HolderStatus::Present) => {}
            Observed::Unknown => missing.push(MissingObservation::Holder),
        }
        let mut nothing_pending = false;
        match facts.pending {
            Observed::Known(items) => {
                nothing_pending = items.is_empty();
                for item in items {
                    if item.sent_at > now {
                        return Err(QueueHolesError::FutureEvidence);
                    }
                    if held && now - item.sent_at >= quiet {
                        let mut finding = row(
                            HoleState::Quiet,
                            key,
                            Some(assignment),
                            rules,
                            &at,
                            HoleSource::Pending { item: item.item },
                        );
                        finding.source_at = Some(timestamp(item.sent_at)?);
                        result.rows.push(finding);
                    }
                }
            }
            Observed::Unknown => missing.push(MissingObservation::PendingReceived),
        }
        match facts.last_write_or_ack {
            Observed::Known(signal) => {
                let origin = match signal {
                    Some(signal) => Some((signal.at, HoleSource::Signal { node: signal.node })),
                    None => assignment
                        .record
                        .offer
                        .as_ref()
                        .map(|offer| {
                            let at = OffsetDateTime::parse(
                                &offer.at,
                                &time::format_description::well_known::Rfc3339,
                            )
                            .map_err(|e| WorkError::BadAssignment {
                                reason: e.to_string(),
                            })?;
                            Ok::<_, WorkError>((
                                at,
                                HoleSource::NoActualSignal {
                                    offer: offer.line.clone(),
                                },
                            ))
                        })
                        .transpose()?,
                };
                if let Some((since, source)) = origin {
                    if since > now {
                        return Err(QueueHolesError::FutureEvidence);
                    }
                    if held && nothing_pending && now - since >= quiet {
                        let mut finding = row(
                            HoleState::NoSignal,
                            key,
                            Some(assignment),
                            rules,
                            &at,
                            source,
                        );
                        finding.source_at = Some(timestamp(since)?);
                        result.rows.push(finding);
                    }
                } else {
                    // No signal and no handover time cannot establish age.
                    missing.push(MissingObservation::ActualWriteOrAck);
                }
            }
            Observed::Unknown => missing.push(MissingObservation::ActualWriteOrAck),
        }
        if let Some(offer) = &assignment.record.offer
            && hands_not_on_it(head, rules, assignment, &offer.line)?
        {
            let offered_at =
                OffsetDateTime::parse(&offer.at, &time::format_description::well_known::Rfc3339)
                    .map_err(|e| WorkError::BadAssignment {
                        reason: e.to_string(),
                    })?;
            if offered_at > now {
                return Err(QueueHolesError::FutureEvidence);
            }
            if now - offered_at >= quiet {
                let mut finding = row(
                    HoleState::NotStarted,
                    key,
                    Some(assignment),
                    rules,
                    &at,
                    HoleSource::Offer {
                        line: offer.line.clone(),
                    },
                );
                finding.source_at = Some(timestamp(offered_at)?);
                result.rows.push(finding);
            }
        }
        for observation in missing {
            let identity = row(
                HoleState::Gone,
                key,
                Some(assignment),
                rules,
                &at,
                HoleSource::HolderObservation,
            );
            result.unknown_evidence.push(UnknownEvidence {
                card_key: key.clone(),
                assignment_id: assignment.id.clone(),
                observation,
                observed_at: at.clone(),
                escalate_to: identity.escalate_to,
            });
        }
    }
    result.hidden.sort_by_key(|row| row.close_handle);
    Ok(result)
}

/// Whether the hands `assignment` was offered to are not yet on it: its state
/// still waits, or it was handed over already running and the line saying so
/// has no Received receipt from them. Work its assignee started by its own
/// report needs no such line, and a stop is not a failure to start.
fn hands_not_on_it(
    head: &WorkHead,
    rules: QueueRules<'_>,
    assignment: &Assignment,
    line: &NodeId,
) -> Result<bool, WorkError> {
    let record = &assignment.record;
    let Some(assignee) = record.assignee.as_deref() else {
        return Ok(false);
    };
    let current = rules.names.current(assignee);
    match rules.queue.state(&record.state).map(|s| s.means) {
        Some(QueueStateMeans::Waiting) => Ok(true),
        Some(QueueStateMeans::Active) => {
            let began = record
                .started_by
                .as_deref()
                .is_some_and(|by| rules.names.current(by) == current);
            Ok(!began
                && !head.receipts_of(line)?.iter().any(|receipt| {
                    receipt.stage == ReceiptStage::Received
                        && rules.names.current(&receipt.to) == current
                }))
        }
        _ => Ok(false),
    }
}
