//! What an agent does next, and handing it over.
//!
//! The read reserves nothing, and asking twice answers the same, because each
//! assignment already names its one assignee. Handing work over writes the
//! offer on the assignment, one addressed line on its card and the event that
//! caused it in ONE write, so there is never an offer no line carried, nor a
//! line that cannot say why. A row with no offer is handed over by the next
//! event of its assignee's, whichever event that is. An offer stands only while
//! the work could be handed over: whatever stops it spends the offer, because
//! an agent that read a stop goes idle and must be told again. A line is a
//! nudge: a session may never see it, so the read stays the truth and an unread
//! line shows on the queue's own report.
//!
//! The server cannot see an idle session. The events that hand work over are
//! explicit ones a board write makes, as `board.queue` declares them.

use std::collections::{BTreeMap, BTreeSet};

use hylla_model::NodeId;
use hylla_settings::{BoardNames, BoardQueue, QueueState, QueueStateMeans, QueueTrigger};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::assignment::{Assignment, AssignmentRecord, assignment_of};
use crate::head::WorkHead;
use crate::sight::{Place, Sight, Subject};
use crate::{
    Author, Rider, WorkEdgeKind, WorkError, WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
    WriteRetry, now_rfc3339,
};

/// What the queue goes by for one call.
#[derive(Debug, Clone, Copy)]
pub struct QueueRules<'a> {
    /// The declared queue.
    pub queue: &'a BoardQueue,
    /// What the caller may see.
    pub sight: &'a Sight,
    /// Who each name means now, so a stored or given alias means its session.
    pub names: &'a BoardNames,
}

impl QueueRules<'_> {
    /// Whether `a` and `b` are one session.
    fn same(&self, a: &str, b: &str) -> bool {
        self.names.current(a) == self.names.current(b)
    }

    fn state_of(&self, record: &AssignmentRecord) -> Option<&QueueState> {
        self.queue.state(&record.state)
    }
}

/// Why and when work was handed over: what activated it, recorded with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueueOffer {
    /// The event that handed it over.
    pub cause: QueueTrigger,
    /// Who made the event happen.
    pub by: String,
    /// When, RFC 3339 in UTC.
    pub at: String,
    /// The addressed line that carries it.
    pub line: NodeId,
    /// The event's own node, which the line's `caused_by` edge names too.
    pub event: NodeId,
    /// The version of the assignment this handover carried. An edit since
    /// leaves it, so a line still unread says which version it spoke of.
    pub generation: Uuid,
}

/// One board write or word that handed work over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueueEvent {
    /// What kind of event it was.
    pub trigger: QueueTrigger,
    /// Who made it happen.
    pub by: String,
    /// When, RFC 3339 in UTC.
    pub at: String,
    /// The node version that was the event. Absent for an agent's word that it
    /// is free, which is about no node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<QueueEventSource>,
}

impl QueueEvent {
    /// Refuses a record that could not say when it happened.
    pub(crate) fn check(&self) -> Result<(), WorkError> {
        if time::OffsetDateTime::parse(&self.at, &time::format_description::well_known::Rfc3339)
            .is_err()
        {
            return Err(WorkError::BadAssignment {
                reason: format!("a queue event's time {:?} is not RFC 3339", self.at),
            });
        }
        Ok(())
    }
}

/// One node at one version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueueEventSource {
    /// The node.
    pub node: NodeId,
    /// Its version.
    pub version: Uuid,
}

/// Why one assignment cannot be handed over now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueWait {
    /// What must finish first has not. Only what the reader may see is named.
    Blocked {
        /// The unfinished blockers the reader sees.
        by: Vec<NodeId>,
        /// How many others it cannot see.
        out_of_sight: usize,
        /// Blockers no longer on the board: nothing can say they finished, so
        /// the work waits until a write stops naming them. A surface counts
        /// these and names none: nothing left proves they were not private.
        gone: Vec<NodeId>,
    },
    /// Its state says stop.
    Held {
        /// The state.
        state: String,
        /// Who stopped it, as the name they had; only they may clear it by a
        /// report.
        by: Option<String>,
    },
    /// It has no place in the queue.
    NoRank,
    /// Its card is in a column no work is handed out from.
    NotEligible {
        /// The column.
        column: Option<String>,
    },
    /// Its card is archived.
    Archived,
    /// Its card is no longer on the board.
    CardGone,
    /// Its state says it is finished.
    Finished,
    /// A state the queue does not declare.
    UndeclaredState {
        /// The state.
        state: String,
    },
}

impl QueueWait {
    /// In words, naming nothing the reader may not see.
    fn said(&self) -> String {
        match self {
            Self::Blocked {
                by,
                out_of_sight,
                gone,
            } => format!(
                "{} blockers are still open, {} of them no longer on the board",
                by.len() + out_of_sight + gone.len(),
                gone.len()
            ),
            Self::Held { state, .. } => format!("its state {state:?} says stop"),
            Self::NoRank => "it has no place in the queue".to_owned(),
            Self::NotEligible { column } => {
                format!("its card's column {column:?} hands out no work")
            }
            Self::Archived => "its card is archived".to_owned(),
            Self::CardGone => "its card is no longer on the board".to_owned(),
            Self::Finished => "it is finished".to_owned(),
            Self::UndeclaredState { state } => {
                format!("its state {state:?} is not one the board's queue declares")
            }
        }
    }
}

/// What an agent does next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NextWork {
    /// It is on this now.
    Current(Assignment),
    /// This is next.
    Next(Assignment),
    /// Nothing can be handed over: each of its assignments says why, lowest
    /// rank first, and none means nothing is assigned to it.
    Waiting(Vec<(Assignment, QueueWait)>),
}

/// The board as one read or one write leaves it: `rows` holds every assignment,
/// each as that write would make it.
struct View<'a> {
    head: &'a WorkHead,
    rules: QueueRules<'a>,
    rows: &'a BTreeMap<NodeId, Assignment>,
}

fn sees_card(sight: &Sight, head: &WorkHead, card: &NodeId) -> Result<Option<bool>, WorkError> {
    if !head.ids_contains(card) {
        return Ok(None);
    }
    let column = head.column_of(card)?;
    Ok(Some(sight.sees_place(Place::Card {
        column: column.as_deref(),
    })))
}

/// Whether what `blocker` names has finished, by typed facts alone. One no
/// longer on the board has not: nothing can say it finished.
fn released(view: &View<'_>, blocker: &NodeId) -> Result<bool, WorkError> {
    let (head, queue) = (view.head, view.rules.queue);
    match WorkNodeKind::of_id(blocker) {
        Some(WorkNodeKind::Assignment) => Ok(view.rows.get(blocker).is_some_and(|row| {
            queue
                .state(&row.record.state)
                .is_some_and(|s| s.means == QueueStateMeans::Finished)
        })),
        Some(WorkNodeKind::Card) => {
            if !head.ids_contains(blocker) {
                return Ok(false);
            }
            Ok(head
                .column_of(blocker)?
                .is_some_and(|column| queue.released_columns.contains(&column)))
        }
        Some(WorkNodeKind::Question) => Ok(head.ids_contains(blocker)
            && !head.sources_into(blocker, WorkEdgeKind::Answers).is_empty()),
        _ => Ok(false),
    }
}

/// Whether the reader may be told `blocker`'s id. An id embeds its card's key,
/// and once that card is gone its column cannot prove it was not private, so a
/// blocker no longer on the board, or an assignment on a card no longer there,
/// is counted and never named.
///
/// # Errors
/// A malformed row.
pub fn sees_blocker(sight: &Sight, head: &WorkHead, blocker: &NodeId) -> Result<bool, WorkError> {
    if !head.ids_contains(blocker) {
        return Ok(false);
    }
    match WorkNodeKind::of_id(blocker) {
        Some(WorkNodeKind::Card) => sight.sees(head, None, Subject::Card(blocker)),
        Some(WorkNodeKind::Question) => sight.sees(head, None, Subject::Entry(blocker)),
        Some(WorkNodeKind::Assignment) => {
            let card = assignment_of(head.node(blocker)?)?.record.card;
            Ok(sees_card(sight, head, &card)?.unwrap_or(false))
        }
        _ => Ok(false),
    }
}

/// What in `record`'s blockers has not finished, as [`QueueWait::Blocked`]
/// says it; `None` when all of it has.
fn open_blockers(
    view: &View<'_>,
    record: &AssignmentRecord,
) -> Result<Option<QueueWait>, WorkError> {
    let mut by = Vec::new();
    let mut out_of_sight = 0;
    let mut gone = Vec::new();
    for blocker in &record.blocked_by {
        if released(view, blocker)? {
            continue;
        }
        if !view.head.ids_contains(blocker) && !view.rows.contains_key(blocker) {
            gone.push(blocker.clone());
        } else if sees_blocker(view.rules.sight, view.head, blocker)? {
            by.push(blocker.clone());
        } else {
            out_of_sight += 1;
        }
    }
    if by.is_empty() && out_of_sight == 0 && gone.is_empty() {
        Ok(None)
    } else {
        Ok(Some(QueueWait::Blocked {
            by,
            out_of_sight,
            gone,
        }))
    }
}

/// What stops work on `record` where it stands, whatever its own state says.
fn place_wait(view: &View<'_>, record: &AssignmentRecord) -> Result<Option<QueueWait>, WorkError> {
    let (head, queue) = (view.head, view.rules.queue);
    if !head.ids_contains(&record.card) {
        return Ok(Some(QueueWait::CardGone));
    }
    if head.node(&record.card)?.archived {
        return Ok(Some(QueueWait::Archived));
    }
    let column = head.column_of(&record.card)?;
    if !column
        .as_ref()
        .is_some_and(|c| queue.eligible_columns.contains(c))
    {
        return Ok(Some(QueueWait::NotEligible { column }));
    }
    if record.rank.is_none() {
        return Ok(Some(QueueWait::NoRank));
    }
    open_blockers(view, record)
}

/// What stops `assignment` being handed over or gone on with, or `None` when
/// nothing does.
fn wait_of(view: &View<'_>, assignment: &Assignment) -> Result<Option<QueueWait>, WorkError> {
    let record = &assignment.record;
    let means = match view.rules.state_of(record) {
        Some(state) => state.means,
        None => {
            return Ok(Some(QueueWait::UndeclaredState {
                state: record.state.clone(),
            }));
        }
    };
    match means {
        QueueStateMeans::Finished => return Ok(Some(QueueWait::Finished)),
        QueueStateMeans::Held => {
            return Ok(Some(QueueWait::Held {
                state: record.state.clone(),
                by: record.held_by.clone(),
            }));
        }
        QueueStateMeans::Waiting | QueueStateMeans::Active => {}
    }
    place_wait(view, record)
}

/// Lowest rank first, an unranked one last, each tie by id so the order is
/// the same on every read.
fn queue_order(assignment: &Assignment) -> (bool, u32, String) {
    (
        assignment.record.rank.is_none(),
        assignment.record.rank.unwrap_or(u32::MAX),
        assignment.id.to_string(),
    )
}

/// What `who` does next. A card the reader may not see gives no row, as if it
/// were not there. Started work that cannot go on says why, like any other, and
/// holds nothing back.
fn next_among(view: &View<'_>, who: &str) -> Result<NextWork, WorkError> {
    let mut own = Vec::new();
    for assignment in view.rows.values() {
        if !assignment
            .record
            .assignee
            .as_deref()
            .is_some_and(|name| view.rules.same(name, who))
        {
            continue;
        }
        if sees_card(view.rules.sight, view.head, &assignment.record.card)? == Some(false) {
            continue;
        }
        own.push(assignment.clone());
    }
    own.sort_by_key(queue_order);
    let mut next = None;
    let mut waiting = Vec::new();
    for assignment in own {
        match wait_of(view, &assignment)? {
            None => {
                if view
                    .rules
                    .state_of(&assignment.record)
                    .is_some_and(|s| s.means == QueueStateMeans::Active)
                {
                    return Ok(NextWork::Current(assignment));
                }
                if next.is_none() {
                    next = Some(assignment);
                }
            }
            Some(QueueWait::Finished) => {}
            Some(wait) => waiting.push((assignment, wait)),
        }
    }
    Ok(match next {
        Some(assignment) => NextWork::Next(assignment),
        None => NextWork::Waiting(waiting),
    })
}

/// Every assignment open in `head`, by id.
fn assignments_in(head: &WorkHead) -> Result<BTreeMap<NodeId, Assignment>, WorkError> {
    head.ids_of(WorkNodeKind::Assignment)
        .into_iter()
        .map(|id| Ok((id.clone(), assignment_of(head.node(&id)?)?)))
        .collect()
}

/// Refuses a report `record` cannot truly become. Only its assignee reports, so
/// this is what that assignee may say from here: a hold that is not its own is
/// not its to touch; it starts only what could be handed over now; it finishes
/// only what it started and nothing still blocks; what is finished stays so
/// until someone else reopens it.
fn may_report(
    view: &View<'_>,
    who: &str,
    record: &AssignmentRecord,
    to: &QueueState,
) -> Result<(), WorkError> {
    let refuse = |reason: String| Err(WorkError::BadAssignment { reason });
    let Some(from) = view.rules.state_of(record) else {
        return refuse(format!(
            "its state {:?} is not one the board's queue declares; its owner must set it",
            record.state
        ));
    };
    if from.means == QueueStateMeans::Held
        && !record
            .held_by
            .as_deref()
            .is_some_and(|by| view.rules.same(by, who))
    {
        return refuse(format!(
            "it was stopped by {}, and only they can clear it",
            record.held_by.as_deref().unwrap_or("someone else")
        ));
    }
    match (from.means, to.means) {
        (QueueStateMeans::Waiting | QueueStateMeans::Held, QueueStateMeans::Active) => {
            match place_wait(view, record)? {
                Some(wait) => refuse(format!("it cannot start: {}", wait.said())),
                None => Ok(()),
            }
        }
        (QueueStateMeans::Active, QueueStateMeans::Finished) => {
            match open_blockers(view, record)? {
                Some(wait) => refuse(format!("it cannot finish: {}", wait.said())),
                None => Ok(()),
            }
        }
        (QueueStateMeans::Waiting | QueueStateMeans::Active, QueueStateMeans::Held) => Ok(()),
        _ => refuse(format!("state {:?} cannot follow {:?}", to.name, from.name)),
    }
}

/// The event one write hands work over for, made once however many it pushes.
pub(crate) struct Cause {
    trigger: QueueTrigger,
    by: String,
    source: Option<QueueEventSource>,
    event: Option<NodeId>,
}

impl Cause {
    pub(crate) fn new(trigger: QueueTrigger, by: &str, source: Option<QueueEventSource>) -> Self {
        Self {
            trigger,
            by: by.to_owned(),
            source,
            event: None,
        }
    }
}

/// One write of the queue: every assignment as it would leave them, and what
/// goes with them.
pub(crate) struct QueueWrite<'a> {
    graph: &'a WorkGraph,
    head: &'a WorkHead,
    rules: QueueRules<'a>,
    rows: BTreeMap<NodeId, WorkNode>,
    touched: BTreeSet<NodeId>,
    riders: Vec<Rider>,
    offered: Vec<NodeId>,
}

impl<'a> QueueWrite<'a> {
    pub(crate) fn new(
        graph: &'a WorkGraph,
        head: &'a WorkHead,
        rules: QueueRules<'a>,
    ) -> Result<Self, WorkError> {
        let mut rows = BTreeMap::new();
        for id in head.ids_of(WorkNodeKind::Assignment) {
            rows.insert(id.clone(), head.node(&id)?);
        }
        Ok(Self {
            graph,
            head,
            rules,
            rows,
            touched: BTreeSet::new(),
            riders: Vec::new(),
            offered: Vec::new(),
        })
    }

    /// `node` is this write's own new version of its assignment: a handover of
    /// it keeps its writer and its version.
    pub(crate) fn place(&mut self, node: WorkNode) {
        self.touched.insert(node.id.clone());
        self.rows.insert(node.id.clone(), node);
    }

    /// The assignment `id` as this write would leave it.
    pub(crate) fn row(&self, id: &NodeId) -> Result<WorkNode, WorkError> {
        self.rows
            .get(id)
            .cloned()
            .ok_or_else(|| WorkError::Corrupt {
                id: id.clone(),
                reason: "the queue's write lost an assignment it read".to_owned(),
            })
    }

    fn assignments(&self) -> Result<BTreeMap<NodeId, Assignment>, WorkError> {
        self.rows
            .values()
            .map(|node| Ok((node.id.clone(), assignment_of(node.clone())?)))
            .collect()
    }

    /// The snapshot `row`'s offer's line landed at, when it is on the board.
    fn told_at(&self, row: &Assignment) -> Option<hylla_model::Snapshot> {
        let line = &row.record.offer.as_ref()?.line;
        self.head
            .ids_contains(line)
            .then(|| self.head.version(line).ok())
            .flatten()
            .map(|version| version.window.version_start)
    }

    /// Spends the offer on every row that cannot be handed over now, and who
    /// started it: its assignee has read that it is stopped, so the event that
    /// frees it must tell them again. Run before anything is handed over.
    pub(crate) fn settle(&mut self) -> Result<(), WorkError> {
        let rows = self.assignments()?;
        let view = View {
            head: self.head,
            rules: self.rules,
            rows: &rows,
        };
        let mut stopped = Vec::new();
        for row in rows.values() {
            let record = &row.record;
            let runs = self.rules.state_of(record).is_some_and(|state| {
                matches!(
                    state.means,
                    QueueStateMeans::Waiting | QueueStateMeans::Active
                )
            });
            if runs
                && (record.offer.is_some() || record.started_by.is_some())
                && place_wait(&view, record)?.is_some()
            {
                stopped.push(row.id.clone());
            }
        }
        for id in stopped {
            let mut node = self.row(&id)?;
            if self.touched.insert(id.clone()) {
                node.author = Author::new(self.rules.queue.writes_as.as_str())?;
                node.uuid = Uuid::new_v4();
            }
            if let Some(record) = &mut node.assignment {
                record.offer = None;
                record.started_by = None;
            }
            self.rows.insert(id, node);
        }
        Ok(())
    }

    /// What `who` does next, as this write would leave the board.
    fn next_of(&self, who: &str) -> Result<NextWork, WorkError> {
        let rows = self.assignments()?;
        next_among(
            &View {
                head: self.head,
                rules: self.rules,
                rows: &rows,
            },
            who,
        )
    }

    /// What `who` is owed a line about: what it does next when it was never
    /// told, when something else was the last it heard of, or when work was put
    /// in its hands while running and it did not start it itself.
    fn owed(&self, who: &str) -> Result<Option<Assignment>, WorkError> {
        let rows = self.assignments()?;
        let view = View {
            head: self.head,
            rules: self.rules,
            rows: &rows,
        };
        Ok(match next_among(&view, who)? {
            NextWork::Next(row) => {
                let told = self.told_at(&row);
                let passed_over = told.is_some_and(|told| {
                    rows.values().any(|other| {
                        other.id != row.id
                            && other
                                .record
                                .assignee
                                .as_deref()
                                .is_some_and(|name| self.rules.same(name, who))
                            && self.told_at(other).is_some_and(|at| at > told)
                    })
                });
                (row.record.offer.is_none() || passed_over).then_some(row)
            }
            NextWork::Current(row) => {
                let began = row
                    .record
                    .started_by
                    .as_deref()
                    .is_some_and(|by| self.rules.same(by, who));
                (row.record.offer.is_none() && !began).then_some(row)
            }
            NextWork::Waiting(_) => None,
        })
    }

    /// The event node of `cause`, written once with the first line it causes.
    fn event_of(&mut self, cause: &mut Cause) -> Result<NodeId, WorkError> {
        if let Some(event) = &cause.event {
            return Ok(event.clone());
        }
        let key = Uuid::new_v4().to_string();
        let mut node = WorkNode::fresh(
            self.graph.id_for(WorkNodeKind::QueueEvent, &key)?,
            WorkNodeKind::QueueEvent,
            Author::new(self.rules.queue.writes_as.as_str())?,
            format!("{:?} by {}", cause.trigger, cause.by),
        );
        node.queue_event = Some(QueueEvent {
            trigger: cause.trigger,
            by: cause.by.clone(),
            at: now_rfc3339().map_err(|reason| WorkError::Clock { reason })?,
            source: cause.source.clone(),
        });
        let id = node.id.clone();
        self.riders.push(Rider {
            node,
            key,
            links: Vec::new(),
        });
        cause.event = Some(id.clone());
        Ok(id)
    }

    /// One line to `to` on `card`, written as the queue, with `event` its cause.
    /// A channel hands no session what it wrote, so a line to the queue's own
    /// name could never arrive: that fails loud instead of being recorded.
    fn line(
        &mut self,
        to: &str,
        card: &NodeId,
        body: String,
        event: NodeId,
    ) -> Result<NodeId, WorkError> {
        let writes_as = self.rules.queue.writes_as.as_str();
        if self.rules.same(to, writes_as) {
            return Err(WorkError::BadAssignment {
                reason: format!(
                    "{to} is the name the board's queue writes as, and no session is handed \
                     what it wrote"
                ),
            });
        }
        let key = Uuid::new_v4().to_string();
        let mut line = WorkNode::fresh(
            self.graph.id_for(WorkNodeKind::Comment, &key)?,
            WorkNodeKind::Comment,
            Author::new(writes_as)?,
            body,
        );
        line.to = vec![self.rules.names.current(to).to_owned()];
        line.notify = Some(true);
        line.sent_at = Some(now_rfc3339().map_err(|reason| WorkError::Clock { reason })?);
        let id = line.id.clone();
        self.riders.push(Rider {
            node: line,
            key,
            links: vec![
                (WorkEdgeKind::On, card.clone()),
                (WorkEdgeKind::CausedBy, event),
            ],
        });
        Ok(id)
    }

    /// Hands `who` what it is owed, when `cause`'s event is declared. Answers
    /// the assignment handed over.
    pub(crate) fn hand_over(
        &mut self,
        who: &str,
        cause: &mut Cause,
    ) -> Result<Option<NodeId>, WorkError> {
        if !self.rules.queue.triggers.contains(&cause.trigger) {
            return Ok(None);
        }
        let Some(chosen) = self.owed(who)? else {
            return Ok(None);
        };
        let assignee = chosen
            .record
            .assignee
            .clone()
            .ok_or_else(|| WorkError::BadAssignment {
                reason: "nothing can be handed to no one".to_owned(),
            })?;
        let writer = Author::new(self.rules.queue.writes_as.as_str())?;
        let mut row = self.row(&chosen.id)?;
        if self.touched.insert(chosen.id.clone()) {
            row.author = writer;
            row.uuid = Uuid::new_v4();
        }
        let generation = row.uuid;
        let title = self
            .head
            .node(&chosen.record.card)?
            .title
            .unwrap_or_default();
        let current = self.rules.names.current(&assignee).to_owned();
        let event = self.event_of(cause)?;
        let started = self
            .rules
            .state_of(&chosen.record)
            .is_some_and(|state| state.means == QueueStateMeans::Active);
        // Started work cannot be reported as started again, so its line says so.
        let (lead, report_when) = if started {
            ("Work already started, now for", "it finishes or stops")
        } else {
            ("Next work for", "you start")
        };
        // A session pinned to one card reaches no queue tool, and its line
        // cannot know that, so it says what such a session does instead.
        let line = self.line(
            &current,
            &chosen.record.card,
            format!(
                "{lead} {current}: {title}. Assignment {}, version {generation}. Call \
                 hylla_board_next to read it, then hylla_assignment_report when {report_when}. \
                 A session without those tools tells {}.",
                chosen.id, cause.by
            ),
            event.clone(),
        )?;
        let mut record = chosen.record;
        record.offer = Some(QueueOffer {
            cause: cause.trigger,
            by: cause.by.clone(),
            at: now_rfc3339().map_err(|reason| WorkError::Clock { reason })?,
            line,
            event,
            generation,
        });
        row.assignment = Some(record);
        self.rows.insert(chosen.id.clone(), row);
        self.offered.push(chosen.id.clone());
        Ok(Some(chosen.id))
    }

    /// Tells `old` the work on `card` left its hands, when `cause`'s event is
    /// declared: it may be running it, and nothing else would stop it.
    pub(crate) fn moved_on(
        &mut self,
        old: &str,
        now: Option<&str>,
        card: &NodeId,
        cause: &mut Cause,
    ) -> Result<(), WorkError> {
        if !self.rules.queue.triggers.contains(&cause.trigger) {
            return Ok(());
        }
        let title = self.head.node(card)?.title.unwrap_or_default();
        let holder = now.unwrap_or("no one");
        let event = self.event_of(cause)?;
        let by = cause.by.clone();
        self.line(
            old,
            card,
            format!(
                "{title} is no longer yours: {holder} holds it now. Stop work on it. Call \
                 hylla_board_available for what you do next. A session without that tool \
                 tells {by}."
            ),
            event,
        )?;
        Ok(())
    }

    /// Hands over what each agent `node` held does next: an agent waiting on
    /// `node` once it has finished, and an agent whose work is on `node` once
    /// that card's place lets the work go on, which holds it just as a blocker
    /// does and no other event would end.
    pub(crate) fn release(&mut self, node: &NodeId, cause: &mut Cause) -> Result<(), WorkError> {
        let rows = self.assignments()?;
        let view = View {
            head: self.head,
            rules: self.rules,
            rows: &rows,
        };
        let finished = released(&view, node)?;
        let mut held: Vec<String> = Vec::new();
        for row in rows.values() {
            let record = &row.record;
            let Some(assignee) = &record.assignee else {
                continue;
            };
            let frees = (finished && record.blocked_by.contains(node))
                || (record.card == *node && place_wait(&view, record)?.is_none());
            if frees {
                let current = self.rules.names.current(assignee).to_owned();
                if !held.contains(&current) {
                    held.push(current);
                }
            }
        }
        for who in held {
            self.hand_over(&who, cause)?;
        }
        Ok(())
    }

    /// Every row this write changed that is already on the board, with what
    /// goes with them. A row new with this write is its caller's to create.
    pub(crate) fn into_parts(self) -> Result<(Vec<(WorkNode, WorkNode)>, Vec<Rider>), WorkError> {
        let mut revisions = Vec::new();
        for id in &self.touched {
            if self.head.ids_contains(id) {
                revisions.push((self.head.node(id)?, self.row(id)?));
            }
        }
        Ok((revisions, self.riders))
    }

    /// Lands this write, answering each assignment it handed over.
    async fn land(self) -> Result<Vec<Assignment>, WorkError> {
        let graph = self.graph;
        let mut offered = Vec::new();
        for id in &self.offered {
            offered.push(assignment_of(self.row(id)?)?);
        }
        let (revisions, riders) = self.into_parts()?;
        if !revisions.is_empty() || !riders.is_empty() {
            graph.land_revisions(revisions, riders, None, None).await?;
        }
        Ok(offered)
    }
}

impl WorkGraph {
    /// What `who` does next, as the board stands. Reserves nothing: asking
    /// again answers the same until something changes.
    ///
    /// # Errors
    /// A malformed row or storage failure.
    pub async fn queue_next(
        &self,
        who: &str,
        rules: QueueRules<'_>,
    ) -> Result<NextWork, WorkError> {
        let head = self.head().await?;
        let rows = assignments_in(&head)?;
        next_among(
            &View {
                head: &head,
                rules,
                rows: &rows,
            },
            who,
        )
    }

    /// What event `id` recorded, as a line's `caused_by` edge or an offer names
    /// it.
    ///
    /// # Errors
    /// [`WorkError::WrongKind`] when `id` is not an event; a missing node; a
    /// malformed row or storage failure.
    pub async fn queue_event(&self, id: &NodeId) -> Result<QueueEvent, WorkError> {
        let node = self.read_node(id).await?;
        let found = node.kind;
        node.queue_event.ok_or_else(|| WorkError::WrongKind {
            id: id.clone(),
            expected: WorkNodeKind::QueueEvent,
            found,
        })
    }

    /// `who` says it is free: it is told what it does next, and that work is
    /// handed over unless the queue declares this event hands out nothing, or
    /// it was handed over already.
    ///
    /// # Errors
    /// [`WorkError::Drift`] when a rival write changed the assignment, for the
    /// caller to ask again; [`WorkError::BadAssignment`] when its line could
    /// never arrive; a malformed row or storage failure.
    pub async fn queue_available(
        &self,
        who: &str,
        rules: QueueRules<'_>,
    ) -> Result<NextWork, WorkError> {
        let head = self.head().await?;
        let mut write = QueueWrite::new(self, &head, rules)?;
        write.settle()?;
        let next = write.next_of(who)?;
        let mut cause = Cause::new(QueueTrigger::Available, rules.names.current(who), None);
        write.hand_over(who, &mut cause)?;
        let offered = write.land().await?;
        Ok(match (next, offered.into_iter().next()) {
            (NextWork::Next(_), Some(row)) => NextWork::Next(row),
            (NextWork::Current(_), Some(row)) => NextWork::Current(row),
            (read, _) => read,
        })
    }

    /// Hands over what `blocker` released, once the write that released it has
    /// landed: a card moved to a releasing column, a card with work on it moved
    /// to a column work is handed out from, or a question answered. Each agent
    /// it held is handed what it does next, in one write; a call made twice
    /// writes nothing. Work the same write left stopped has its offer spent,
    /// whatever the queue declares, so what frees it later tells its agent. A
    /// failure leaves each of them to be handed its work by its next event.
    /// Answers each assignment handed over.
    ///
    /// # Errors
    /// [`WorkError::Drift`] when rival writes outlasted the declared wait;
    /// [`WorkError::BadAssignment`] when a line could never arrive; a malformed
    /// row or storage failure.
    pub async fn queue_released(
        &self,
        blocker: &NodeId,
        by: &str,
        rules: QueueRules<'_>,
    ) -> Result<Vec<Assignment>, WorkError> {
        let retry = WriteRetry::new(self.lock);
        loop {
            match self.queue_released_once(blocker, by, rules).await {
                Err(WorkError::Drift { .. }) if retry.again() => {}
                other => return other,
            }
        }
    }

    async fn queue_released_once(
        &self,
        blocker: &NodeId,
        by: &str,
        rules: QueueRules<'_>,
    ) -> Result<Vec<Assignment>, WorkError> {
        let head = self.head().await?;
        let mut write = QueueWrite::new(self, &head, rules)?;
        write.settle()?;
        if !head.ids_contains(blocker) {
            return write.land().await;
        }
        let source = QueueEventSource {
            node: blocker.clone(),
            version: head.node(blocker)?.uuid,
        };
        let mut cause = Cause::new(
            QueueTrigger::Released,
            rules.names.current(by),
            Some(source),
        );
        write.release(blocker, &mut cause)?;
        write.land().await
    }

    /// `who` says where its assignment stands: its declared `state` and, for a
    /// stop, why. Only the assignee of the version it read may say, and only
    /// what the row may truly become. A state that means finished or held hands
    /// over what comes next, and a finish hands over what it released, in the
    /// same write.
    ///
    /// # Errors
    /// [`WorkError::BadAssignment`] for someone who is not its assignee, an
    /// undeclared state, a missing reason or a state its row may not take now;
    /// [`WorkError::AssignmentDrift`] over a version that is not the one there;
    /// [`WorkError::Drift`] when rival writes to the next work outlasted the
    /// declared wait; storage failure.
    #[allow(clippy::too_many_arguments)]
    pub async fn assignment_report(
        &self,
        who: &str,
        id: &NodeId,
        version: Uuid,
        state: &str,
        note: Option<String>,
        rules: QueueRules<'_>,
        limits: &WorkLimits,
    ) -> Result<Assignment, WorkError> {
        let declared = rules
            .queue
            .state(state)
            .ok_or_else(|| WorkError::BadAssignment {
                reason: format!("state {state:?} is not one the board's queue declares"),
            })?;
        if declared.means == QueueStateMeans::Held && note.is_none() {
            return Err(WorkError::BadAssignment {
                reason: "a stop needs its reason in note".to_owned(),
            });
        }
        if let Some(note) = &note {
            limits.check_body("note", note)?;
        }
        let retry = WriteRetry::new(self.lock);
        loop {
            match self
                .assignment_report_once(who, id, version, declared, note.clone(), rules)
                .await
            {
                // A rival on other work leaves this report's version standing.
                Err(WorkError::Drift { id: drifted, .. }) if drifted != *id && retry.again() => {}
                other => return other,
            }
        }
    }

    async fn assignment_report_once(
        &self,
        who: &str,
        id: &NodeId,
        version: Uuid,
        to: &QueueState,
        note: Option<String>,
        rules: QueueRules<'_>,
    ) -> Result<Assignment, WorkError> {
        let head = self.head().await?;
        let refused = || WorkError::BadAssignment {
            reason: format!("{who} holds no such assignment"),
        };
        if !head.ids_contains(id) || WorkNodeKind::of_id(id) != Some(WorkNodeKind::Assignment) {
            return Err(refused());
        }
        let read = head.node(id)?;
        let mut record = read.assignment.clone().ok_or_else(refused)?;
        if !record
            .assignee
            .as_deref()
            .is_some_and(|name| rules.same(name, who))
            || sees_card(rules.sight, &head, &record.card)? == Some(false)
        {
            return Err(refused());
        }
        if read.uuid != version {
            return Err(WorkError::AssignmentDrift {
                current: Some(read.uuid.to_string()),
            });
        }
        let current = rules.names.current(who).to_owned();
        {
            let rows = assignments_in(&head)?;
            let view = View {
                head: &head,
                rules,
                rows: &rows,
            };
            may_report(&view, who, &record, to)?;
        }
        record.state = to.name.clone();
        record.note = note;
        record.held_by = (to.means == QueueStateMeans::Held).then(|| current.clone());
        record.started_by = (to.means == QueueStateMeans::Active).then(|| current.clone());
        record.at = now_rfc3339().map_err(|reason| WorkError::Clock { reason })?;
        let mut next = read.clone();
        next.author = Author::new(who)?;
        next.assignment = Some(record);
        next.uuid = Uuid::new_v4();
        let reported = assignment_of(next.clone())?;
        let source = QueueEventSource {
            node: id.clone(),
            version: next.uuid,
        };

        let mut write = QueueWrite::new(self, &head, rules)?;
        write.place(next);
        write.settle()?;
        if matches!(to.means, QueueStateMeans::Finished | QueueStateMeans::Held) {
            let mut stopped = Cause::new(QueueTrigger::Finished, &current, Some(source.clone()));
            write.hand_over(&current, &mut stopped)?;
        }
        if to.means == QueueStateMeans::Finished {
            let mut freed = Cause::new(QueueTrigger::Released, &current, Some(source));
            write.release(id, &mut freed)?;
        }
        match write.land().await {
            Ok(_) => Ok(reported),
            Err(WorkError::Drift { id: drifted, .. }) if drifted == *id => {
                Err(WorkError::AssignmentDrift {
                    current: self
                        .read_node(id)
                        .await
                        .ok()
                        .map(|node| node.uuid.to_string()),
                })
            }
            Err(other) => Err(other),
        }
    }
}
