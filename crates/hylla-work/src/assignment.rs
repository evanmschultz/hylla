//! Who owes a card's work, who does it, and where it sits in the queue: one
//! node per duty on a card.
//!
//! An assignment hangs on nothing, as a draft does: no edge ties it to its
//! card, so the row alone adds no thread line, moves no card in its column and
//! makes no new version of the card. A handover in the same write adds its
//! line, which is thread activity like any comment. An assignment names its card
//! in its own record, and a card deleted since leaves it naming nothing, for the
//! queue's reads to report rather than hide, and for a write to close.
//!
//! Each write names the version it was written over, so two writers racing
//! from one version cannot both land. The row and whatever it hands over land
//! in one write, so there is no failure between them to recover from or report.

use hylla_model::{Node, NodeId};
use hylla_settings::{QueueStateMeans, QueueTrigger};
use hylla_storage::{CasDriftCause, StorageError};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::address::address;
use crate::queue::{Cause, QueueEventSource, QueueOffer, QueueRules, QueueWrite, sees_blocker};
use crate::{
    Author, Rider, WorkError, WorkGraph, WorkLimits, WorkNode, WorkNodeKind, WriteRetry,
    check_recipients, decode, now_rfc3339,
};

/// What an assignment node records beside its scope text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssignmentRecord {
    /// The card the duty is on.
    pub card: NodeId,
    /// Which duty, where one card holds several; absent for the card's one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duty: Option<String>,
    /// Who answers for it, by board name; absent while no one does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Who does it, by board name; absent while it is unstaffed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    /// Its place in the queue, lowest first; absent while it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rank: Option<u32>,
    /// A state the board's queue declares.
    pub state: String,
    /// What must finish first: cards, assignments, or questions to be answered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<NodeId>,
    /// Why its assignee stopped it, as they said; gone once it runs again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Who stopped it, while its state says stop. An assignee clears only its
    /// own stop by a report, so a hold set on it stays set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_by: Option<String>,
    /// Who started it by their own report, so no line tells them of what they
    /// began; absent once it changes hands, stops running, or cannot go on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by: Option<String>,
    /// When and why it was handed to its assignee; absent until it was, and
    /// cleared when it changes hands, runs again after a stop or a finish, or
    /// something stops it, since its assignee must then be told again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer: Option<QueueOffer>,
    /// When it was last written, RFC 3339 in UTC.
    pub at: String,
}

impl AssignmentRecord {
    /// Refuses a record that could not say what it assigns.
    pub(crate) fn check(&self) -> Result<(), WorkError> {
        let bad = |reason: String| Err(WorkError::BadAssignment { reason });
        if WorkNodeKind::of_id(&self.card) != Some(WorkNodeKind::Card) {
            return bad(format!("{} is not a card's id", self.card));
        }
        if let Some(duty) = &self.duty
            && (duty.trim().is_empty() || duty.trim() != duty)
        {
            return bad(format!("duty {duty:?} is blank or padded"));
        }
        for name in [&self.owner, &self.assignee, &self.held_by, &self.started_by]
            .into_iter()
            .flatten()
        {
            check_recipients(std::slice::from_ref(name))?;
        }
        if self.state.trim().is_empty() {
            return bad("its state is blank".to_owned());
        }
        for blocker in &self.blocked_by {
            if !matches!(
                WorkNodeKind::of_id(blocker),
                Some(WorkNodeKind::Card | WorkNodeKind::Assignment | WorkNodeKind::Question)
            ) {
                return bad(format!(
                    "{blocker} cannot block: name a card, an assignment or a question"
                ));
            }
        }
        if time::OffsetDateTime::parse(&self.at, &time::format_description::well_known::Rfc3339)
            .is_err()
        {
            return bad(format!("its time {:?} is not RFC 3339", self.at));
        }
        Ok(())
    }
}

/// One assignment as it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assignment {
    /// Its own id, which a blocker names.
    pub id: NodeId,
    /// This version of it: a write names it to be written over.
    pub version: Uuid,
    /// Who wrote this version.
    pub author: Author,
    /// The full scope it carries, as written.
    pub scope: String,
    /// What it records.
    pub record: AssignmentRecord,
}

pub(crate) fn assignment_of(node: WorkNode) -> Result<Assignment, WorkError> {
    let record = node.assignment.ok_or_else(|| WorkError::Corrupt {
        id: node.id.clone(),
        reason: "an assignment node carries no record".to_owned(),
    })?;
    Ok(Assignment {
        id: node.id,
        version: node.uuid,
        author: node.author,
        scope: node.body,
        record,
    })
}

/// What a write of an assignment says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssignmentSet {
    /// The card the duty is on.
    pub card: NodeId,
    /// Which duty, where one card holds several.
    pub duty: Option<String>,
    /// Who answers for it.
    pub owner: Option<String>,
    /// Who does it.
    pub assignee: Option<String>,
    /// Its place in the queue.
    pub rank: Option<u32>,
    /// A state the queue declares.
    pub state: String,
    /// What must finish first.
    pub blocked_by: Vec<NodeId>,
    /// The full scope it carries.
    pub scope: String,
    /// Who writes it.
    pub author: Author,
}

/// A write of an assignment refused.
#[derive(Debug, thiserror::Error)]
pub enum AssignmentError {
    /// Another writer changed it since this one read it, or it is not as the
    /// write said. What is there now rides along.
    #[error("this assignment changed since it was read; read it again")]
    Stale {
        /// The assignment as it is now; `None` when it has never been written.
        current: Option<Box<Assignment>>,
    },
    /// Its state, card, scope or a name was refused.
    #[error(transparent)]
    Work(#[from] WorkError),
}

/// The assignment's key: one per duty on a card. Each part is escaped as one
/// key segment, and the separator cannot occur in either, so no two pairs of
/// card and duty share a key.
fn assignment_key(card: &NodeId, duty: Option<&str>) -> String {
    let part = |raw: &str| {
        raw.replace('%', "%25")
            .replace('/', "%2F")
            .replace('.', "%2E")
    };
    format!(
        "{}.{}",
        part(card.as_str()),
        duty.map_or(String::new(), part)
    )
}

impl WorkGraph {
    fn assignment_id(&self, card: &NodeId, duty: Option<&str>) -> Result<NodeId, WorkError> {
        self.id_for(WorkNodeKind::Assignment, &assignment_key(card, duty))
    }

    async fn assignment_row(
        &self,
        card: &NodeId,
        duty: Option<&str>,
    ) -> Result<Option<(Node, WorkNode)>, WorkError> {
        let id = self.assignment_id(card, duty)?;
        match self.storage.get_node(&self.scope, &id).await {
            Ok(row) => {
                let node = decode(&row)?;
                if node.kind != WorkNodeKind::Assignment {
                    return Err(WorkError::WrongKind {
                        id,
                        expected: WorkNodeKind::Assignment,
                        found: node.kind,
                    });
                }
                Ok(Some((row, node)))
            }
            Err(StorageError::NodeNotFound { .. }) => Ok(None),
            Err(other) => Err(other.into()),
        }
    }

    /// The assignment of `duty` on `card`, or `None` when none was written.
    ///
    /// # Errors
    /// A malformed row or storage failure.
    pub async fn assignment(
        &self,
        card: &NodeId,
        duty: Option<&str>,
    ) -> Result<Option<Assignment>, WorkError> {
        self.assignment_row(card, duty)
            .await?
            .map(|(_, node)| assignment_of(node))
            .transpose()
    }

    /// Every assignment on the board, in no promised order.
    ///
    /// # Errors
    /// A malformed row or storage failure.
    pub async fn assignments(&self) -> Result<Vec<Assignment>, WorkError> {
        self.nodes_of(WorkNodeKind::Assignment)
            .await?
            .into_iter()
            .map(assignment_of)
            .collect()
    }

    /// Writes an assignment over the version `base` the writer read, `None`
    /// for a first write, with anything the write hands over, in one write: a
    /// failure leaves nothing landed.
    ///
    /// A name given is stored as the one current name it means. A new assignee
    /// must be a bound session or one of `known`, and never the name the queue
    /// writes its lines as. Blockers still on the board that the writer cannot
    /// see stay, whatever the write names, since it cannot have meant to drop
    /// them. A write that says stop makes the stop its writer's, so its assignee
    /// cannot clear it. A write on a card no longer on the board can only finish
    /// a duty that was already written.
    ///
    /// # Errors
    /// [`AssignmentError::Stale`], with what is there now, when `base` is not
    /// the version there; [`WorkError::BadAssignment`] for a state the queue
    /// does not declare, a name it cannot reach or a record that cannot stand;
    /// [`WorkError::TooLong`] for scope over `limits`; a card that is not on
    /// the board; [`WorkError::Drift`] when rival writes to other work outlasted
    /// the declared wait; storage failure.
    pub async fn assignment_set(
        &self,
        set: AssignmentSet,
        base: Option<Uuid>,
        rules: QueueRules<'_>,
        known: &[String],
        limits: &WorkLimits,
    ) -> Result<Assignment, AssignmentError> {
        let own = self.assignment_id(&set.card, set.duty.as_deref())?;
        let retry = WriteRetry::new(self.lock);
        loop {
            match self
                .assignment_set_once(set.clone(), base, rules, known, limits)
                .await
            {
                // A rival on other work leaves this write's base standing.
                Err(AssignmentError::Work(WorkError::Drift { id, .. }))
                    if id != own && retry.again() => {}
                other => return other,
            }
        }
    }

    async fn assignment_set_once(
        &self,
        set: AssignmentSet,
        base: Option<Uuid>,
        rules: QueueRules<'_>,
        known: &[String],
        limits: &WorkLimits,
    ) -> Result<Assignment, AssignmentError> {
        let means = rules
            .queue
            .state(&set.state)
            .ok_or_else(|| WorkError::BadAssignment {
                reason: format!(
                    "state {:?} is not one the board's queue declares",
                    set.state
                ),
            })?
            .means;
        limits.check_body("scope", &set.scope)?;
        let own = self.assignment_id(&set.card, set.duty.as_deref())?;
        let head = self.head().await?;
        let read = if head.ids_contains(&own) {
            Some(head.node(&own)?)
        } else {
            None
        };
        match self.read_node(&set.card).await {
            Ok(card) => {
                if card.kind != WorkNodeKind::Card {
                    return Err(WorkError::WrongKind {
                        id: card.id,
                        expected: WorkNodeKind::Card,
                        found: card.kind,
                    }
                    .into());
                }
                if card.column.is_none() {
                    return Err(WorkError::NotABoardCard { id: card.id }.into());
                }
            }
            Err(WorkError::Storage(StorageError::NodeNotFound { .. }))
                if read.is_some() && means == QueueStateMeans::Finished => {}
            Err(other) => return Err(other.into()),
        }
        let read = match (read, base) {
            (None, None) => None,
            (Some(read), Some(base)) if read.uuid == base => Some(read),
            _ => {
                return Err(self
                    .assignment_stale(&set.card, set.duty.as_deref())
                    .await?);
            }
        };
        let was = read.as_ref().and_then(|node| node.assignment.as_ref());

        let names = rules.names;
        let assignee = match &set.assignee {
            Some(name)
                if was
                    .and_then(|w| w.assignee.as_deref())
                    .is_some_and(|held| names.current(held) == names.current(name)) =>
            {
                Some(names.current(name).to_owned())
            }
            Some(name) => {
                let mut current = address(
                    names,
                    known,
                    &rules.queue.writes_as,
                    std::slice::from_ref(name),
                )
                .map_err(|refused| WorkError::BadAssignment {
                    reason: format!(
                        "assignee {name:?}: {refused}; the board's queue writes as {:?}",
                        rules.queue.writes_as
                    ),
                })?;
                current.pop()
            }
            None => None,
        };
        let same_hands = was.filter(|w| match (w.assignee.as_deref(), assignee.as_deref()) {
            (Some(held), Some(now)) => names.current(held) == now,
            (None, None) => true,
            _ => false,
        });
        let by = names.current(set.author.as_str()).to_owned();

        // Same hands: an edit is not a new handover, and must not send another
        // line, unless it puts stopped or finished work back to run, which its
        // assignee has to hear of. The reason for a stop goes with the stop.
        let means_of =
            |record: &AssignmentRecord| rules.queue.state(&record.state).map(|state| state.means);
        let was_means = same_hands.and_then(means_of);
        let runs = matches!(means, QueueStateMeans::Waiting | QueueStateMeans::Active);
        let ran = matches!(
            was_means,
            Some(QueueStateMeans::Waiting | QueueStateMeans::Active)
        );
        let offer = same_hands
            .filter(|_| ran || !runs)
            .and_then(|w| w.offer.clone());
        let note = same_hands.filter(|_| !runs).and_then(|w| w.note.clone());
        // This write cannot say whether it means to keep an assignee's stop or
        // to set a hold of its own, and an assignee clearing a hold is the worse
        // of the two mistakes, so whoever writes a stop owns it.
        let held_by = (means == QueueStateMeans::Held).then(|| by.clone());
        let started_by = same_hands
            .filter(|_| means == QueueStateMeans::Active)
            .and_then(|w| w.started_by.clone());

        // What is still on the board and out of the writer's sight is not its
        // to drop: a private blocker, or an unfinished duty whose card went,
        // which only finishing can end. A blocker with no row left can never
        // finish, so a write stopping naming it is what clears it.
        let mut blocked_by = set.blocked_by;
        for blocker in was.map_or(&[][..], |w| w.blocked_by.as_slice()) {
            if !blocked_by.contains(blocker)
                && head.ids_contains(blocker)
                && !sees_blocker(rules.sight, &head, blocker)?
            {
                blocked_by.push(blocker.clone());
            }
        }
        let record = AssignmentRecord {
            note,
            held_by,
            started_by,
            offer,
            card: set.card.clone(),
            duty: set.duty.clone(),
            owner: set.owner.map(|name| names.current(&name).to_owned()),
            assignee: assignee.clone(),
            rank: set.rank,
            state: set.state,
            blocked_by,
            at: now_rfc3339().map_err(|reason| WorkError::Clock { reason })?,
        };
        record.check()?;
        if record.blocked_by.contains(&own) {
            return Err(WorkError::BadAssignment {
                reason: "an assignment cannot wait on itself".to_owned(),
            }
            .into());
        }

        // One told of this work, or running it, is told when it leaves their
        // hands; nothing else would stop them. One never told has nothing to
        // stop, and a card out of sight or gone takes no line.
        let told_old = was.filter(|w| {
            same_hands.is_none()
                && match rules.queue.state(&w.state).map(|state| state.means) {
                    Some(QueueStateMeans::Finished) => false,
                    Some(QueueStateMeans::Active) => true,
                    _ => w.offer.is_some(),
                }
        });
        let reachable = head.ids_contains(&set.card)
            && rules
                .sight
                .sees(&head, None, crate::sight::Subject::Card(&set.card))?;
        let told_old = told_old
            .filter(|_| reachable)
            .and_then(|w| w.assignee.clone());
        let was_finished = was
            .and_then(|w| rules.queue.state(&w.state))
            .is_some_and(|state| state.means == QueueStateMeans::Finished);

        let next = match &read {
            Some(read) => {
                let mut next = read.clone();
                next.author = set.author;
                next.body = set.scope;
                next.assignment = Some(record);
                next.uuid = Uuid::new_v4();
                next
            }
            None => {
                let mut fresh =
                    WorkNode::fresh(own.clone(), WorkNodeKind::Assignment, set.author, set.scope);
                fresh.assignment = Some(record);
                fresh
            }
        };
        let source = QueueEventSource {
            node: own.clone(),
            version: next.uuid,
        };

        let mut write = QueueWrite::new(self, &head, rules)?;
        write.place(next);
        write.settle()?;
        let mut assigned = Cause::new(QueueTrigger::Assigned, &by, Some(source.clone()));
        if let Some(old) = &told_old {
            write.moved_on(old, assignee.as_deref(), &set.card, &mut assigned)?;
        }
        if let Some(who) = &assignee {
            write.hand_over(who, &mut assigned)?;
        }
        if means == QueueStateMeans::Finished && !was_finished {
            let mut freed = Cause::new(QueueTrigger::Released, &by, Some(source));
            write.release(&own, &mut freed)?;
        }
        let written = write.row(&own)?;
        let (revisions, mut riders) = write.into_parts()?;

        let landed = if read.is_some() {
            self.land_revisions(revisions, riders, None, None).await
        } else if revisions.is_empty() {
            let key = assignment_key(&set.card, set.duty.as_deref());
            return match self.insert_with(written, &key, &[], riders, None).await {
                Ok((node, _)) => Ok(assignment_of(node)?),
                Err(WorkError::AlreadyExists { .. }) => Err(self
                    .assignment_stale(&set.card, set.duty.as_deref())
                    .await?),
                Err(other) => Err(other.into()),
            };
        } else {
            riders.insert(
                0,
                Rider {
                    node: written.clone(),
                    key: assignment_key(&set.card, set.duty.as_deref()),
                    links: Vec::new(),
                },
            );
            self.land_revisions(revisions, riders, None, None).await
        };
        match landed {
            Ok(()) => Ok(assignment_of(written)?),
            Err(WorkError::Drift { id, .. }) if id == own => Err(self
                .assignment_stale(&set.card, set.duty.as_deref())
                .await?),
            Err(WorkError::Storage(StorageError::CasDrift {
                id,
                cause: CasDriftCause::AnchorDrift,
                ..
            })) if id == own => Err(self
                .assignment_stale(&set.card, set.duty.as_deref())
                .await?),
            Err(other) => Err(other.into()),
        }
    }

    /// The refusal of a write that was not over the version there, with what
    /// is there now.
    async fn assignment_stale(
        &self,
        card: &NodeId,
        duty: Option<&str>,
    ) -> Result<AssignmentError, WorkError> {
        Ok(AssignmentError::Stale {
            current: self.assignment(card, duty).await?.map(Box::new),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(raw: &str) -> NodeId {
        serde_json::from_value(serde_json::Value::String(raw.to_owned())).expect("id")
    }

    fn record() -> AssignmentRecord {
        AssignmentRecord {
            card: id("hylla.work@main/card/plan"),
            duty: None,
            owner: Some("orch".to_owned()),
            assignee: None,
            rank: Some(1),
            state: "queued".to_owned(),
            blocked_by: vec![id("hylla.work@main/question/ask")],
            note: None,
            held_by: None,
            started_by: None,
            offer: None,
            at: "2026-10-31T12:00:00Z".to_owned(),
        }
    }

    /// A stored record that could not say what it assigns is refused as it is
    /// read: each field that could be wrong, one at a time.
    #[test]
    fn a_record_that_cannot_say_what_it_assigns_is_refused() {
        record().check().expect("the control reads");
        for (what, bad) in [
            (
                "card",
                AssignmentRecord {
                    card: id("hylla.work@main/question/ask"),
                    ..record()
                },
            ),
            (
                "duty",
                AssignmentRecord {
                    duty: Some(" ".to_owned()),
                    ..record()
                },
            ),
            (
                "owner",
                AssignmentRecord {
                    owner: Some("two words\n".to_owned()),
                    ..record()
                },
            ),
            (
                "state",
                AssignmentRecord {
                    state: " ".to_owned(),
                    ..record()
                },
            ),
            (
                "blocker",
                AssignmentRecord {
                    blocked_by: vec![id("hylla.work@main/comment/said")],
                    ..record()
                },
            ),
            (
                "time",
                AssignmentRecord {
                    at: "yesterday".to_owned(),
                    ..record()
                },
            ),
        ] {
            assert!(bad.check().is_err(), "{what}: {bad:?}");
        }
    }

    /// Different pairs of card and duty never share a key, however their text
    /// could be read together.
    #[test]
    fn no_two_duties_share_a_key() {
        let a = id("hylla.work@main/card/plan.x");
        let b = id("hylla.work@main/card/plan");
        let keys = [
            assignment_key(&a, None),
            assignment_key(&a, Some("y")),
            assignment_key(&b, Some("x")),
            assignment_key(&b, Some("x.y")),
            assignment_key(&b, None),
        ];
        let unique: std::collections::BTreeSet<_> = keys.iter().collect();
        assert_eq!(unique.len(), keys.len(), "{keys:?}");
        assert!(keys.iter().all(|k| !k.contains('/')), "{keys:?}");
    }
}
