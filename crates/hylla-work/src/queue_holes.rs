//! Read-only queue defects, with external observations kept distinct from stored facts.

use std::collections::{BTreeMap, BTreeSet};

use futures::TryStreamExt;
use hylla_model::{Node, NodeId, NodeQuery, Snapshot, SnapshotPredicate};
use hylla_settings::QueueStateMeans;
use serde::Serialize;
use time::OffsetDateTime;

use crate::assignment::{Assignment, assignment_of};
use crate::queue::QueueRules;
use crate::sight::Place;
use crate::{Author, WorkError, WorkGraph, WorkNodeKind};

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueueHoles {
    pub snapshot: Snapshot,
    pub rows: Vec<QueueHole>,
    pub unknown_evidence: Vec<UnknownEvidence>,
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
    #[error(transparent)]
    Work(#[from] WorkError),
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
            .unwrap_or_else(|| rules.names.current("orch").to_owned()),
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

impl WorkGraph {
    /// Every visible structural hole and observed escalation reason, without a
    /// cap. `last_placement` authorizes deleted cards against the CURRENT Sight.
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
    pub async fn queue_holes(
        &self,
        rules: Option<QueueRules<'_>>,
        developer: &Author,
        now: OffsetDateTime,
        mut last_placement: impl FnMut(
            &NodeId,
            Snapshot,
        ) -> Result<Option<LastCardPlacement>, QueueHolesError>,
        mut evidence: impl FnMut(&Assignment, &crate::WorkHead) -> Result<HoleEvidence, QueueHolesError>,
    ) -> Result<QueueHoles, QueueHolesError> {
        let rules = rules.ok_or(QueueHolesError::QueueAbsent)?;
        let at = timestamp(now)?;
        let head = self.head().await?;
        // History is bounded by the same pin; later edits and deletions cannot
        // change the identity or first author of a card in this read.
        let history: Vec<Node> = self
            .storage
            .nodes(NodeQuery {
                scope: Some(self.scope.clone()),
                kinds: vec![WorkNodeKind::Card.as_str().into()],
                snapshot: Some(SnapshotPredicate::AtOrAfter(
                    Snapshot::committed(0).map_err(WorkError::from)?,
                )),
                ..NodeQuery::default()
            })
            .try_filter(|row| std::future::ready(row.version.version_start <= head.at()))
            .try_collect()
            .await
            .map_err(WorkError::from)?;
        let mut first = BTreeMap::<NodeId, &Node>::new();
        let mut last = BTreeMap::<NodeId, &Node>::new();
        for row in &history {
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
        let mut result = QueueHoles {
            snapshot: head.at(),
            rows: Vec::new(),
            unknown_evidence: Vec::new(),
        };
        let mut assigned = BTreeSet::new();
        let mut visible = Vec::new();
        for id in head.ids_of(WorkNodeKind::Assignment) {
            let assignment = assignment_of(head.node(&id)?)?;
            let card = &assignment.record.card;
            let gone = !head.ids_contains(card);
            let declared = rules.queue.state(&assignment.record.state);
            if gone && declared.is_some_and(|s| s.means == QueueStateMeans::Finished) {
                // Finished deleted work owes no historical authorization.
                continue;
            }
            let historical = if gone {
                let place = last_placement(card, head.at())?
                    .ok_or(QueueHolesError::LastPlacementUnknown)?;
                let stored = last
                    .get(card)
                    .ok_or(QueueHolesError::LastPlacementUnknown)?;
                let node = crate::decode(stored)?;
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
                None => head.column_of(card)?,
            };
            if !rules.sight.sees_place(Place::Card {
                column: column.as_deref(),
            }) {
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
            let column = head.column_of(&card)?;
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
                && let (Some(who), Some(rank)) =
                    (&assignment.record.assignee, assignment.record.rank)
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
        let quiet = time::Duration::minutes(i64::from(rules.queue.quiet_minutes));
        for (assignment, key, eligible) in &visible {
            if !eligible || assignment.record.assignee.is_none() {
                continue;
            }
            let facts = evidence(assignment, &head)?;
            if (matches!(&facts.last_write_or_ack, Observed::Known(_))
                || matches!(&facts.pending, Observed::Known(_)))
                && facts.read_at != Some(head.at())
            {
                return Err(QueueHolesError::EvidenceSnapshotMismatch);
            }
            let mut missing = Vec::new();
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
            match facts.pending {
                Observed::Known(items) => {
                    for item in items {
                        if item.sent_at > now {
                            return Err(QueueHolesError::FutureEvidence);
                        }
                        if now - item.sent_at >= quiet {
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
                                .map_err(|e| {
                                    WorkError::BadAssignment {
                                        reason: e.to_string(),
                                    }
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
                        if now - since >= quiet {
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
            if rules
                .queue
                .state(&assignment.record.state)
                .is_some_and(|s| s.means == QueueStateMeans::Waiting)
                && let Some(offer) = &assignment.record.offer
            {
                let offered_at = OffsetDateTime::parse(
                    &offer.at,
                    &time::format_description::well_known::Rfc3339,
                )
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
        Ok(result)
    }
}
