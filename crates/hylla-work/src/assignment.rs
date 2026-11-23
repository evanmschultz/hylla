//! Who owes a card's work, who does it, and where it sits in the queue: one
//! node per duty on a card.
//!
//! A duty is its own record, and one `duty_of` edge, opened by its first write,
//! links it to its card in the graph. The row and the edge add no thread line,
//! move no card in its column and make no new version of the card: every read
//! of a thread, an order or a card's last change picks edges by kind, and a
//! write of the duty revises only the duty's own row. A handover in the same
//! write adds its line, which is thread activity like any comment.
//!
//! Every read that lists a card's duties goes by the id, which starts with the
//! card's, never by the edge. A duty also names its card in its own record. A
//! card's delete closes the edge with the card and leaves the duty naming
//! nothing, for the queue's reads to report rather than hide, and for a write to
//! close.
//!
//! Each write names the version it was written over, so two writers racing
//! from one version cannot both land. The row and whatever it hands over land
//! in one write, so there is no failure between them to recover from or report.

use futures::TryStreamExt;
use hylla_model::{Edge, Node, NodeId, NodeIdBuilder, NodeQuery, Snapshot, SnapshotPredicate};
use hylla_settings::{QueueStateMeans, QueueTrigger};
use hylla_storage::{CasDriftCause, StorageError};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::address::address;
use crate::queue::{
    Cause, QueueEventSource, QueueOffer, QueueRules, QueueWait, QueueWrite, sees_blocker,
};
use crate::sight::Place;
use crate::{
    Author, Rider, WorkEdgeKind, WorkError, WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
    WriteRetry, check_recipients, decode, now_rfc3339,
};

/// What an assignment node records beside its scope text.
///
/// Unknown fields are read past so an older build reads a row a newer one wrote.
/// Required fields stay required, so a row that cannot say what it assigns is
/// still refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    /// That an agent this duty named as owner or assignee has ended, and who
    /// was told. Kept while the owner and the assignee stay the same names;
    /// gone once either changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder_ended: Option<HolderEnded>,
    /// When it was last written, RFC 3339 in UTC.
    pub at: String,
}

/// The mark an ended agent leaves on each unfinished duty it owned or did.
///
/// Unknown fields are read past, as on the record that carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HolderEnded {
    /// The ended agent's board name, as current when it was marked.
    pub name: String,
    /// The caller's token for this one ending, such as the agent's short id.
    /// A second call with the same token marks nothing again.
    pub ending: String,
    /// Who the notice went to; empty when no notice could be written.
    #[serde(default)]
    pub told: Vec<String>,
    /// Whether nobody held the queue, so the duty has no one to answer for it.
    #[serde(default)]
    pub orphaned: bool,
    /// When it was marked, RFC 3339 in UTC.
    pub at: String,
}

impl HolderEnded {
    /// Refuses a mark that could not say who ended or when.
    pub(crate) fn check(&self) -> Result<(), WorkError> {
        let bad = |reason: String| Err(WorkError::BadAssignment { reason });
        check_recipients(std::slice::from_ref(&self.name))?;
        check_recipients(&self.told)?;
        if self.ending.trim().is_empty() {
            return bad("the ending token of an ended holder is blank".to_owned());
        }
        if time::OffsetDateTime::parse(&self.at, &time::format_description::well_known::Rfc3339)
            .is_err()
        {
            return bad(format!(
                "the time {:?} an ended holder was marked is not RFC 3339",
                self.at
            ));
        }
        Ok(())
    }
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
        if let Some(mark) = &self.holder_ended {
            mark.check()?;
        }
        Ok(())
    }
}

/// A job for which the core can check an assignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclaredJob {
    /// Check a fixture on the `fixture-check` duty.
    FixtureCheck,
}

/// An authenticated identity, not authority to run a job. No live issuer exists.
pub struct TrustedSession {
    assignee: String,
}

/// Why a declared job cannot run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobRefusal {
    /// The job does not belong to the requested duty.
    WrongDuty,
    /// No assignment exists for this card and duty.
    MissingAssignment,
    /// The requested assignment version is no longer current.
    StaleAssignment,
    /// No authenticated session was supplied.
    MissingTrustedSession,
    /// The session is not the assigned holder.
    WrongAssignee,
    /// No independent proof binds the session to this assignment generation.
    UnverifiedGeneration,
}

/// A decision about a job, never an executable grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobDecision {
    /// The job must not run.
    Refused(JobRefusal),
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

/// The card and duty the id of an assignment was made from. A row that cannot be read
/// cannot say them, and a new version of it has to. `None` for an id no such key made.
pub(crate) fn card_and_duty_of(id: &NodeId) -> Option<(NodeId, Option<String>)> {
    let key = id.as_str().rsplit('/').next()?;
    let (card, duty) = key.split_once('.')?;
    let part = |raw: &str| {
        raw.replace("%2F", "/")
            .replace("%2E", ".")
            .replace("%25", "%")
    };
    let card: NodeId = serde_json::from_value(serde_json::Value::String(part(card))).ok()?;
    let duty = (!duty.is_empty()).then(|| part(duty));
    (WorkNodeKind::of_id(&card) == Some(WorkNodeKind::Card)
        && assignment_key(&card, duty.as_deref()) == key)
        .then_some((card, duty))
}

/// Whether `edge` is a duty's `duty_of` edge to the card its id names. Read from
/// the ids alone, so a duty row that cannot be read still answers.
pub(crate) fn is_duty_edge_to_its_card(edge: &Edge) -> bool {
    edge.relation_kind.as_deref() == Some(WorkEdgeKind::DutyOf.as_str())
        && WorkNodeKind::of_id(&edge.from) == Some(WorkNodeKind::Assignment)
        && card_and_duty_of(&edge.from).is_some_and(|(card, _)| card == edge.to)
}

/// Refuses all but a finish written as the queue's holder. A row whose reader cannot be
/// told what it holds has nothing else to be asked, so this is decided before any row is
/// read.
fn check_holder_finishes(
    state: &str,
    author: &Author,
    rules: QueueRules<'_>,
) -> Result<(), WorkError> {
    rules.check_writes_for_agents()?;
    let finishes = rules
        .queue
        .state(state)
        .is_some_and(|declared| declared.means == QueueStateMeans::Finished);
    if !finishes {
        return Err(WorkError::BadAssignment {
            reason: format!("state {state:?} is not one that finishes a row"),
        });
    }
    let holder = rules.names.current(&rules.queue.holds_by);
    if rules.names.current(author.as_str()) != holder {
        return Err(WorkError::BadAssignment {
            reason: format!("only {holder} closes or repairs a row this way"),
        });
    }
    Ok(())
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

    /// Check one declared job against its duty. A matching revision identifies
    /// the row but does not prove a grant survived a handover.
    ///
    /// # Errors
    /// Returns the scoped lookup error for malformed or unreadable storage.
    pub async fn job_decision(
        &self,
        card: &NodeId,
        duty: &str,
        version: Uuid,
        job: DeclaredJob,
        session: Option<&TrustedSession>,
    ) -> Result<JobDecision, WorkError> {
        let assignment = self.assignment(card, Some(duty)).await?;
        let expected_duty = match job {
            DeclaredJob::FixtureCheck => "fixture-check",
        };
        let refusal = match (assignment, session) {
            _ if duty != expected_duty => JobRefusal::WrongDuty,
            (None, _) => JobRefusal::MissingAssignment,
            (Some(row), _) if row.version != version => JobRefusal::StaleAssignment,
            (_, None) => JobRefusal::MissingTrustedSession,
            (Some(row), Some(session))
                if row.record.assignee.as_deref() != Some(session.assignee.as_str()) =>
            {
                JobRefusal::WrongAssignee
            }
            _ => JobRefusal::UnverifiedGeneration,
        };
        Ok(JobDecision::Refused(refusal))
    }

    /// Every assignment on the board, in no promised order.
    ///
    /// # Errors
    /// A malformed row or storage failure.
    pub async fn assignments(&self) -> Result<Vec<Assignment>, WorkError> {
        self.assignment_rows().await?.into_iter().collect()
    }

    /// Every assignment row on the board, each as it reads, so a caller that
    /// must go on past a bad one can. Reads by id, since an assignment's id says
    /// what it is and no index leads with a row's kind: a board's cost here is
    /// its assignments, whatever else it holds.
    pub(crate) async fn assignment_rows(
        &self,
    ) -> Result<Vec<Result<Assignment, WorkError>>, WorkError> {
        Ok(self
            .assignment_nodes()
            .await?
            .iter()
            .map(|row| decode(row).and_then(assignment_of))
            .collect())
    }

    /// Every assignment row on the board as stored, by the same id range as
    /// [`Self::assignment_rows`].
    pub(crate) async fn assignment_nodes(&self) -> Result<Vec<Node>, WorkError> {
        let ids = NodeIdBuilder::new(&self.artifact)
            .segment(WorkNodeKind::Assignment.segment())
            .build();
        let rows: Vec<Node> = self
            .storage
            .open_nodes_with_id_prefix(&self.scope, &format!("{ids}/"))
            .try_collect()
            .await?;
        Ok(rows)
    }

    /// One mark and the assignment rows open at it. The id range reads what is open
    /// now, which is what was open at the mark only when no write landed across the
    /// read. When one did, the rows come from the pinned read, at a scan's cost.
    pub(crate) async fn pinned_assignment_nodes(&self) -> Result<(Snapshot, Vec<Node>), WorkError> {
        self.pinned_assignment_nodes_after_mark(|| std::future::ready(()))
            .await
    }

    /// [`pinned_assignment_nodes`](Self::pinned_assignment_nodes), with `after_mark` run
    /// between the mark and the read: where a rival can land across it.
    pub(crate) async fn pinned_assignment_nodes_after_mark<F, Fut>(
        &self,
        after_mark: F,
    ) -> Result<(Snapshot, Vec<Node>), WorkError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let at = self.high_water().await?;
        after_mark().await;
        let rows = self.assignment_nodes().await?;
        if self.high_water().await? == at {
            return Ok((at, rows));
        }
        Ok((at, self.assignment_nodes_at(at).await?))
    }

    /// Every assignment row open at `at`. An id range reads only what is open now, so
    /// a read at an older pin scans for the kind instead.
    pub(crate) async fn assignment_nodes_at(&self, at: Snapshot) -> Result<Vec<Node>, WorkError> {
        let rows: Vec<Node> = self
            .storage
            .nodes(NodeQuery {
                scope: Some(self.scope.clone()),
                kinds: vec![WorkNodeKind::Assignment.as_str().into()],
                snapshot: Some(SnapshotPredicate::At(at)),
                ..NodeQuery::default()
            })
            .try_collect()
            .await?;
        Ok(rows)
    }

    /// The ids of the duties on `card`, read from the ids alone: a duty's id
    /// starts with its card's, so a caller with no business in the rows does not
    /// depend on being able to read them.
    pub(crate) async fn assignment_ids_on(&self, card: &NodeId) -> Result<Vec<NodeId>, WorkError> {
        let rows = self.assignment_nodes_on(card).await?;
        Ok(rows.into_iter().map(|row| row.core.id).collect())
    }

    /// The rows of the duties on `card` open now, by the card's own id range: a
    /// duty's id starts with its card's, so the read costs this card's duties and
    /// none of the board's others.
    pub(crate) async fn assignment_nodes_on(&self, card: &NodeId) -> Result<Vec<Node>, WorkError> {
        let first = self.assignment_id(card, None)?;
        let rows: Vec<Node> = self
            .storage
            .open_nodes_with_id_prefix(&self.scope, first.as_str())
            .try_collect()
            .await?;
        Ok(rows)
    }

    /// The rows of the duties on `card` open at `at`. An id range reads only
    /// what is open now, so this scans every duty on the board at `at` and keeps
    /// the ones in the card's id range.
    pub(crate) async fn assignment_nodes_on_at(
        &self,
        card: &NodeId,
        at: Snapshot,
    ) -> Result<Vec<Node>, WorkError> {
        let first = self.assignment_id(card, None)?;
        Ok(self
            .assignment_nodes_at(at)
            .await?
            .into_iter()
            .filter(|row| row.core.id.as_str().starts_with(first.as_str()))
            .collect())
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
    /// does not declare, a name it cannot reach, a record that cannot stand, or
    /// a writer other than the queue's `holds_by` stopping a duty or writing
    /// over any stop but the own stop of an assignee who is not `holds_by`,
    /// whatever name set it: the holder's stop on a duty assigned to itself, and
    /// a stopped duty naming no one who stopped it, stay the holder's;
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
        let own = self.assignment_id(&set.card, set.duty.as_deref())?;
        let mut named = set.blocked_by.clone();
        named.push(set.card.clone());
        let head = self.queue_view(&named).await?;
        let read = if head.ids_contains(&own) {
            Some(head.node(&own)?)
        } else {
            None
        };
        // A scope already stored passes whatever the limit became, or lowering the
        // limit would leave a row no write could finish.
        if read.as_ref().is_none_or(|row| row.body != set.scope) {
            limits.check_body("scope", &set.scope)?;
        }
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
        let holder = names.current(&rules.queue.holds_by);
        if by != holder {
            // An approval is the declared holder's and only that name lifts it, so
            // another writer neither ends one nor takes it over, and a stop written
            // here would be one its named writer could clear. An assignee stops by
            // its own report. The name a hold was set under may no longer mean the
            // holder, and re-declaring the holder must not free what the old one
            // set, so anything but an assignee's own stop stays the holder's. A
            // stopped row naming no one cannot be shown to be an assignee's own
            // stop, and its assignee cannot report it clear either.
            let guarded = was.and_then(|w| match w.held_by.as_deref() {
                Some(name) => {
                    let held = names.current(name);
                    let own_stop = held != holder
                        && w.assignee
                            .as_deref()
                            .is_some_and(|assignee| names.current(assignee) == held);
                    (!own_stop).then(|| format!("{held} set this hold"))
                }
                None => rules
                    .queue
                    .state(&w.state)
                    .is_some_and(|state| state.means == QueueStateMeans::Held)
                    .then(|| "this hold names no one who set it".to_owned()),
            });
            if let Some(said) = guarded {
                return Err(WorkError::BadAssignment {
                    reason: format!("{said}, and only {holder} can change it"),
                }
                .into());
            }
            if means == QueueStateMeans::Held {
                return Err(WorkError::BadAssignment {
                    reason: format!(
                        "only {holder} writes a stop here; an assignee stops by its own report"
                    ),
                }
                .into());
            }
        }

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
        let owner = set.owner.map(|name| names.current(&name).to_owned());
        // The mark of an ended holder speaks of the hands it was set on, so a
        // write that keeps both names keeps it and any other drops it.
        let same_name = |held: Option<&str>, now: Option<&str>| match (held, now) {
            (Some(held), Some(now)) => names.current(held) == names.current(now),
            (None, None) => true,
            _ => false,
        };
        let holder_ended = was
            .filter(|w| {
                same_name(w.owner.as_deref(), owner.as_deref())
                    && same_name(w.assignee.as_deref(), assignee.as_deref())
            })
            .and_then(|w| w.holder_ended.clone());
        let record = AssignmentRecord {
            note,
            held_by,
            started_by,
            offer,
            holder_ended,
            card: set.card.clone(),
            duty: set.duty.clone(),
            owner,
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
        // Any write taking running work out of its active state leaves a row settling
        // cannot see, yet whoever runs it would go on working unless told here. A row
        // no longer started or offered was told once already. Its own writer needs no
        // telling, and a private card takes no line.
        let halted = same_hands
            .filter(|w| {
                was_means == Some(QueueStateMeans::Active)
                    && (w.offer.is_some() || w.started_by.is_some())
                    && means != QueueStateMeans::Active
                    && reachable
            })
            .and_then(|w| w.assignee.as_deref())
            .filter(|holder| names.current(holder) != by)
            .map(|holder| {
                let why = match means {
                    QueueStateMeans::Finished => QueueWait::Finished.said(),
                    QueueStateMeans::Held => QueueWait::Held {
                        state: record.state.clone(),
                        by: record.held_by.clone(),
                    }
                    .said(),
                    QueueStateMeans::Waiting | QueueStateMeans::Active => {
                        format!("its state {:?} puts it back to wait", record.state)
                    }
                };
                (holder.to_owned(), why)
            });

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
        if let Some((holder, why)) = halted {
            write.note_halted(&own, &set.card, &holder, why);
        }
        write.settle()?;
        let mut assigned = Cause::new(QueueTrigger::Assigned, &by, Some(source.clone()));
        if let Some(old) = &told_old {
            write.moved_on(old, assignee.as_deref(), &set.card, &mut assigned)?;
        }
        if let Some(who) = &assignee {
            write.hand_over(who, &mut assigned)?;
        }
        let mut freed = Cause::new(QueueTrigger::Released, &by, Some(source));
        if means == QueueStateMeans::Finished && !was_finished {
            write.release(&own, &mut freed)?;
        }
        write.hand_over_stopped(&mut freed)?;
        let written = write.row(&own)?;
        let (revisions, mut riders) = write.into_parts()?;

        // A first write is made only on a card read above as on the board, so
        // it carries its edge to the card. Storage checks the card is still open
        // when the write lands, so a card deleted since refuses the write rather
        // than leave the edge on a closed card.
        let to_card = [(WorkEdgeKind::DutyOf, set.card.clone())];
        let landed = if read.is_some() {
            self.land_revisions(revisions, riders, None, None).await
        } else if revisions.is_empty() {
            let key = assignment_key(&set.card, set.duty.as_deref());
            return match self
                .insert_with(written, &key, &to_card, riders, None)
                .await
            {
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
                    links: to_card.to_vec(),
                },
            );
            self.land_revisions(revisions, riders, None, None).await
        };
        match landed {
            Ok(()) => Ok(assignment_of(written)?),
            // The card closed after the read above, by a delete that won the
            // race: the same refusal that read gives for a card not there.
            Err(WorkError::Storage(StorageError::CasDrift {
                id,
                cause: CasDriftCause::TargetAbsent,
                ..
            })) if read.is_none() && id == set.card => {
                Err(WorkError::Storage(StorageError::NodeNotFound {
                    scope: self.scope.clone(),
                    id,
                })
                .into())
            }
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

    /// Finishes the row whose current version is `handle`, keeping everything else it
    /// holds, when that row is one [`board_holes`](Self::board_holes) lists as hidden:
    /// unfinished, on a card no longer on the board, whose last column `rules`'s sight
    /// may not see. It releases what waits on that row as any finish does.
    ///
    /// `None` for every other `handle`: one naming nothing, a row in sight, a row on a
    /// card still on the board, a finished row, and a row rewritten since, whose handle
    /// has moved. A caller cannot tell these apart, so a handle cannot probe for a row.
    ///
    /// # Errors
    /// [`WorkError::BadAssignment`] for a state that does not finish, a writer other
    /// than the queue's `holds_by`, or a person's sight, each decided before any row
    /// is read; a malformed row or storage failure.
    pub async fn close_hidden_row(
        &self,
        handle: Uuid,
        state: &str,
        author: Author,
        rules: QueueRules<'_>,
        limits: &WorkLimits,
    ) -> Result<Option<Assignment>, WorkError> {
        check_holder_finishes(state, &author, rules)?;
        let Some(row) = self
            .assignment_rows()
            .await?
            .into_iter()
            .filter_map(Result::ok)
            .find(|row| row.version == handle)
        else {
            return Ok(None);
        };
        let open = rules
            .queue
            .state(&row.record.state)
            .is_none_or(|declared| declared.means != QueueStateMeans::Finished);
        let hidden = match self.gone_card_place(&row.record.card).await? {
            Some(place) => {
                place.column.is_some()
                    && !rules.sight.sees_place(Place::GoneCard {
                        column: place.column.as_deref(),
                    })
            }
            None => false,
        };
        if !open || !hidden {
            return Ok(None);
        }
        let closing = AssignmentSet {
            card: row.record.card,
            duty: row.record.duty,
            owner: row.record.owner,
            assignee: row.record.assignee,
            rank: row.record.rank,
            state: state.to_owned(),
            blocked_by: row.record.blocked_by,
            scope: row.scope,
            author,
        };
        match self
            .assignment_set(closing, Some(handle), rules, &[], limits)
            .await
        {
            Ok(closed) => Ok(Some(closed)),
            // Its handle moved, or rival writes outlasted the wait. Either way the reader
            // reads the holes again, and a drift's text could name a row it may not see.
            Err(AssignmentError::Stale { .. } | AssignmentError::Work(WorkError::Drift { .. })) => {
                Ok(None)
            }
            Err(AssignmentError::Work(other)) => Err(other),
        }
    }

    /// Writes a new version of the row `id` when that row cannot be read: finished in
    /// `state`, and carrying only what its id says, since nothing else in it can be
    /// trusted. Its old version stays as closed history, and later writes of the row go
    /// on from this one. No one is told: nothing left says who held it. The caller
    /// releases what waits on it, as [`Self::queue_released`] does for any finish.
    ///
    /// `None` for an id naming a row that can be read, naming nothing, or naming what a
    /// rival wrote over first. A caller cannot tell these apart, so this cannot probe.
    ///
    /// # Errors
    /// [`WorkError::BadAssignment`] for a state that does not finish, a writer other
    /// than the queue's `holds_by`, or a person's sight, each decided before any row is
    /// read; [`WorkError::Corrupt`] for a bad row whose id no key could have made;
    /// storage failure.
    pub async fn repair_bad_row(
        &self,
        id: &NodeId,
        state: &str,
        author: Author,
        rules: QueueRules<'_>,
    ) -> Result<Option<Assignment>, WorkError> {
        check_holder_finishes(state, &author, rules)?;
        if WorkNodeKind::of_id(id) != Some(WorkNodeKind::Assignment) {
            return Ok(None);
        }
        let stored = match self.storage.get_node(&self.scope, id).await {
            Ok(row) => row,
            Err(StorageError::NodeNotFound { .. }) => return Ok(None),
            Err(other) => return Err(other.into()),
        };
        if decode(&stored).and_then(assignment_of).is_ok() {
            return Ok(None);
        }
        let (card, duty) = card_and_duty_of(id).ok_or_else(|| WorkError::Corrupt {
            id: id.clone(),
            reason: "a row that cannot be read has an id naming no card".to_owned(),
        })?;
        let mut next = WorkNode::fresh(id.clone(), WorkNodeKind::Assignment, author, String::new());
        let record = AssignmentRecord {
            card,
            duty,
            owner: None,
            assignee: None,
            rank: None,
            state: state.to_owned(),
            blocked_by: Vec::new(),
            note: None,
            held_by: None,
            started_by: None,
            offer: None,
            holder_ended: None,
            at: now_rfc3339().map_err(|reason| WorkError::Clock { reason })?,
        };
        record.check()?;
        next.assignment = Some(record);
        if !self.land_over_unreadable(&stored, &mut next).await? {
            return Ok(None);
        }
        Ok(Some(assignment_of(next)?))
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
            holder_ended: None,
            at: "2026-10-31T12:00:00Z".to_owned(),
        }
    }

    #[tokio::test]
    async fn job_decision_refuses_wrong_identity_and_reassignment_back_to_matching_identity() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let mut cascade = hylla_config::Cascade::new();
        for definition in [
            hylla_config::STORAGE_WRITE_DEFAULTS_TOML,
            hylla_config::WORK_LIMITS_DEFAULTS_TOML,
        ] {
            cascade.push(hylla_config::Layer::defaults(definition).expect("definition"));
        }
        let work = WorkGraph::open_at(&path, &cascade).await.expect("open");
        let author = Author::new("orchestrator").expect("author");
        let card = work
            .create_card(
                crate::NewCard {
                    key: "handover".into(),
                    author: author.clone(),
                    title: "Handover".into(),
                    column: "ready".into(),
                    body: "job".into(),
                    to: vec![],
                },
                &crate::DeclaredColumns::new(["ready"]).expect("columns"),
            )
            .await
            .expect("card");
        let mut queue = hylla_settings::shipped_board_queue().expect("queue");
        queue.triggers.clear();
        let rules = QueueRules {
            queue: &queue,
            names: &hylla_settings::BoardNames::default(),
            sight: &crate::Sight::new(crate::Reader::Agent, Default::default()),
        };
        let limits = WorkLimits::resolve(&cascade).expect("limits");
        let known = [String::from("b-an1"), String::from("b-an2")];
        let duty = "fixture-check";
        let assign = |who: &str, base| {
            work.assignment_set(
                AssignmentSet {
                    card: card.id.clone(),
                    duty: Some(duty.into()),
                    owner: None,
                    assignee: Some(who.into()),
                    rank: None,
                    state: "queued".into(),
                    blocked_by: vec![],
                    scope: "check fixture".into(),
                    author: author.clone(),
                },
                base,
                rules,
                &known,
                &limits,
            )
        };
        let session = TrustedSession {
            assignee: "b-an1".into(),
        };
        let decide = |version| {
            work.job_decision(
                &card.id,
                duty,
                version,
                DeclaredJob::FixtureCheck,
                Some(&session),
            )
        };
        let first = assign("b-an1", None).await.expect("assign A");
        assert_eq!(
            work.job_decision(
                &card.id,
                duty,
                first.version,
                DeclaredJob::FixtureCheck,
                None
            )
            .await
            .expect("read without identity"),
            JobDecision::Refused(JobRefusal::MissingTrustedSession)
        );
        assert_eq!(
            decide(first.version)
                .await
                .expect("read with matching identity"),
            JobDecision::Refused(JobRefusal::UnverifiedGeneration)
        );
        let away = assign("b-an2", Some(first.version))
            .await
            .expect("assign B");
        assert_eq!(
            decide(away.version).await.expect("read B"),
            JobDecision::Refused(JobRefusal::WrongAssignee)
        );
        let back = assign("b-an1", Some(away.version))
            .await
            .expect("assign A again");
        assert_ne!(back.version, first.version);
        assert_eq!(
            decide(first.version).await.expect("read old request"),
            JobDecision::Refused(JobRefusal::StaleAssignment)
        );
        assert_eq!(
            decide(back.version).await.expect("read current request"),
            JobDecision::Refused(JobRefusal::UnverifiedGeneration)
        );
    }

    fn mark() -> HolderEnded {
        HolderEnded {
            name: "b-gone".to_owned(),
            ending: "aaaaaa".to_owned(),
            told: vec!["orch".to_owned()],
            orphaned: false,
            at: "2026-10-31T12:00:00Z".to_owned(),
        }
    }

    /// A stored record that could not say what it assigns is refused as it is
    /// read: each field that could be wrong, one at a time.
    #[test]
    fn a_record_that_cannot_say_what_it_assigns_is_refused() {
        record().check().expect("the control reads");
        AssignmentRecord {
            holder_ended: Some(mark()),
            ..record()
        }
        .check()
        .expect("the control with a mark reads");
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
            (
                "ended holder's token",
                AssignmentRecord {
                    holder_ended: Some(HolderEnded {
                        ending: " ".to_owned(),
                        ..mark()
                    }),
                    ..record()
                },
            ),
            (
                "ended holder's name",
                AssignmentRecord {
                    holder_ended: Some(HolderEnded {
                        name: " gone".to_owned(),
                        ..mark()
                    }),
                    ..record()
                },
            ),
            (
                "ended holder's time",
                AssignmentRecord {
                    holder_ended: Some(HolderEnded {
                        at: "yesterday".to_owned(),
                        ..mark()
                    }),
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

    fn assignment_id_for(card: &str, duty: Option<&str>) -> NodeId {
        id(&format!(
            "hylla.work@main/assignment/{}",
            assignment_key(&id(card), duty)
        ))
    }

    /// An id gives back the card and duty it was made from, whatever either holds, and
    /// nothing for an id no key could have made.
    #[test]
    fn an_assignment_id_gives_back_its_card_and_duty() {
        for (card, duty) in [
            ("hylla.work@main/card/plan", None),
            ("hylla.work@main/card/plan.x", None),
            ("hylla.work@main/card/plan", Some("ship")),
            ("hylla.work@main/card/plan.x", Some("a.b/c")),
            ("hylla.work@main/card/50%2F", Some("100%2E.%25")),
        ] {
            assert_eq!(
                card_and_duty_of(&assignment_id_for(card, duty)),
                Some((id(card), duty.map(str::to_owned))),
                "{card} {duty:?}"
            );
        }
        for raw in [
            "hylla.work@main/assignment/no-separator",
            "hylla.work@main/assignment/not-a-card.duty",
            "hylla.work@main/assignment/hylla%2Ework@main%2Fquestion%2Fask.",
            "hylla.work@main/assignment/hylla%2Ework@main%2Fcard%2Fplan.a.b",
        ] {
            assert_eq!(card_and_duty_of(&id(raw)), None, "{raw}");
        }
    }
}
