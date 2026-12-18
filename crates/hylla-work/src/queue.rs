//! What an agent does next, and handing it over.
//!
//! The read reserves nothing, and asking twice answers the same, because each
//! assignment already names its one assignee. Handing work over writes the
//! offer on the assignment, one addressed line on its card and the event that
//! caused it in ONE write, so there is never an offer no line carried, nor a
//! line that cannot say why. A row with no offer is handed over by the next
//! event of its assignee's, whichever event that is. An offer stands only while
//! the work could be handed over: whatever stops it spends the offer, because
//! an agent that read a stop goes idle and must be told again. The write that
//! stops a row hands that row's assignee its next work, whoever made the write,
//! because nothing later can say the agent was left waiting. A session running a
//! row a write stopped is told so once by a line of its own, which hands over
//! nothing. A line is a nudge: a session may never see it, so the read stays the
//! truth and an unread line shows on the queue's own report.
//!
//! Lines are read by agents, so a write goes by what an agent sees, and a read of
//! what caused one gives the source only to who may see it now. A row whose
//! assignee has come to mean the queue's own name stays that assignee's: no line
//! can reach it, so it gets none, stops no one else, and shows on the report.
//!
//! The server cannot see an idle session. The events that hand work over are
//! explicit ones a board write makes, as `board.queue` declares them, and a look
//! each session's own serve makes, so a row left with no offer, by a failed push or
//! a stop since spent, reaches that session whatever it does or does not ask. A line
//! that landed and went unread keeps its offer, so a look says nothing more about it:
//! only a channel's replay of what was not acknowledged covers that.

use std::collections::{BTreeMap, BTreeSet};

use hylla_model::NodeId;
use hylla_settings::{
    BoardNames, BoardQueue, BoardSettled, QueueState, QueueStateMeans, QueueTrigger,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::assignment::{Assignment, AssignmentRecord, assignment_of};
use crate::board::BoardColumns;
use crate::head::WorkHead;
use crate::sight::{Place, Reader, Sight, Subject};
use crate::{
    Author, BoardChange, ChangeLine, ColumnGuard, Rider, WorkEdgeKind, WorkError, WorkGraph,
    WorkLimits, WorkNode, WorkNodeKind, WriteRetry, now_rfc3339,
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
    /// The declared columns.
    pub columns: &'a BoardColumns,
    /// The columns whose cards are settled.
    pub settled: &'a BoardSettled,
}

impl QueueRules<'_> {
    /// Whether `a` and `b` are one session.
    fn same(&self, a: &str, b: &str) -> bool {
        self.names.current(a) == self.names.current(b)
    }

    /// Whether `who` means the name the queue writes as, which no line can reach.
    pub(crate) fn is_queue_name(&self, who: &str) -> bool {
        self.same(who, &self.queue.writes_as)
    }

    /// Refuses a write going by a person's sight. Its lines are read by agents, so
    /// a sight that takes in the person's own cards could put one on such a card.
    pub(crate) fn check_writes_for_agents(&self) -> Result<(), WorkError> {
        if self.sight.reader() == Reader::Agent {
            return Ok(());
        }
        Err(WorkError::BadAssignment {
            reason: "a queue write goes by what an agent sees, since agents read its lines"
                .to_owned(),
        })
    }

    fn state_of(&self, record: &AssignmentRecord) -> Option<&QueueState> {
        self.queue.state(&record.state)
    }

    /// Why the queue's declared column (`moves_into` of `board.queue`) takes no card: it is
    /// not a column the board declares, or its cards are the person's alone. `None` when it
    /// takes cards or none is declared. The queue then moves no card, and the work a release
    /// frees is handed over where its card stands, so a badly set column never stops work
    /// from finishing; whoever reported or moved hears this warning in its outcome.
    #[must_use]
    pub fn moves_into_fault(&self) -> Option<String> {
        moves_into_fault(self.queue, self.columns)
    }

    /// [`Self::moves_into_fault`], for a write that leaves row `row` in `state`, when that
    /// write would have moved a card had the column been sound: `state` finishes the row, it
    /// was not finished in `before`, the board as read before the write, a release hands out
    /// work, and a row waiting to start waits on it there. A row in `before` that cannot be
    /// read is passed over. `None` otherwise.
    #[must_use]
    pub fn finish_fault(&self, before: &WorkHead, row: &NodeId, state: &str) -> Option<String> {
        let means = |state: &str| self.queue.state(state).map(|declared| declared.means);
        if means(state) != Some(QueueStateMeans::Finished)
            || !self.queue.triggers.contains(&QueueTrigger::Released)
        {
            return None;
        }
        let fault = self.moves_into_fault()?;
        let rows: Vec<AssignmentRecord> = before
            .ids_of(WorkNodeKind::Assignment)
            .into_iter()
            .filter_map(|id| Some(assignment_of(before.node(&id).ok()?).ok()?.record))
            .collect();
        let was_finished = before
            .node(row)
            .ok()
            .and_then(|node| node.assignment)
            .is_some_and(|record| means(&record.state) == Some(QueueStateMeans::Finished));
        let frees = rows.iter().any(|record| {
            means(&record.state) == Some(QueueStateMeans::Waiting)
                && record.blocked_by.contains(row)
        });
        (!was_finished && frees).then_some(fault)
    }
}

/// The refusal of `state`, a word `queue` does not declare. It lists every word the
/// queue declares, with what each means to it, so the sender can send one.
pub(crate) fn undeclared_state(queue: &BoardQueue, state: &str) -> String {
    let declared: Vec<String> = queue
        .states
        .iter()
        .map(|s| format!("{:?} ({})", s.name, means_word(s.means)))
        .collect();
    let listed = match declared.split_last() {
        None => "none".to_owned(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    };
    format!("state {state:?} is not one the board's queue declares; it declares {listed}")
}

/// How a handover line asks for the start: with the first state `queue` declares as
/// active, which [`BoardQueue::check`] requires.
fn start_ask(queue: &BoardQueue) -> String {
    queue
        .states
        .iter()
        .find(|s| s.means == QueueStateMeans::Active)
        .map_or_else(
            || ", then hylla_assignment_report when you start".to_owned(),
            |start| {
                format!(
                    ", then hylla_assignment_report with the state {:?} when you start",
                    start.name
                )
            },
        )
}

/// What `means` is called in the queue's setting: its stored spelling.
fn means_word(means: QueueStateMeans) -> String {
    serde_json::to_value(means)
        .ok()
        .and_then(|word| word.as_str().map(str::to_owned))
        .unwrap_or_else(|| format!("{means:?}"))
}

/// [`QueueRules::moves_into_fault`] for `queue` over `columns`.
pub(crate) fn moves_into_fault(queue: &BoardQueue, columns: &BoardColumns) -> Option<String> {
    let into = queue.moves_into.as_deref()?;
    let why = if columns.get(into).is_err() {
        "which is not a column the board declares"
    } else if columns.is_private(into) {
        "whose cards are the person's alone"
    } else {
        return None;
    };
    Some(format!(
        "board.queue moves_into names {into}, {why}, so the queue moves no card into it: the \
         work a release frees is handed over where its card stands. Change moves_into in \
         board.queue"
    ))
}

/// The refusal of a line to `to`, the name the queue writes as.
fn no_line_reaches(to: &str) -> WorkError {
    WorkError::BadAssignment {
        reason: format!(
            "{to} is the name the board's queue writes as, and no session is handed what it wrote"
        ),
    }
}

/// Why and when work was handed over: what activated it, recorded with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
pub struct QueueEvent {
    /// What kind of event it was.
    pub trigger: QueueTrigger,
    /// Who made it happen.
    pub by: String,
    /// When, RFC 3339 in UTC.
    pub at: String,
    /// The node version that was the event. Absent for an agent's word that it
    /// is free and for its serve's own look, which are about no node, for a node
    /// deleted, which has no version left to name, and for a card's move that starts the
    /// cards under it, whose new version that same write makes. A read withholds it from
    /// a reader who may not see that node now, because its id embeds its card's key.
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
    pub(crate) fn said(&self) -> String {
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
            Self::NotEligible { column: None } => "its card is in no column".to_owned(),
            Self::NotEligible {
                column: Some(column),
            } => format!("its card's column {column} hands out no work"),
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
/// each as that write would make it, and `entered` every card that write moves.
struct View<'a> {
    head: &'a WorkHead,
    rules: QueueRules<'a>,
    rows: &'a BTreeMap<NodeId, Assignment>,
    entered: Option<&'a BTreeMap<NodeId, Entered>>,
}

impl View<'_> {
    /// The column `card` stands in as this view leaves it.
    fn column_of(&self, card: &NodeId) -> Result<Option<String>, WorkError> {
        if let Some(entered) = self.entered.and_then(|moved| moved.get(card)) {
            return Ok(Some(entered.into.clone()));
        }
        self.head.column_of(card)
    }

    /// Whether the reader sees `card` where this view leaves it; `None` when it is not on
    /// the board.
    fn sees_card(&self, card: &NodeId) -> Result<Option<bool>, WorkError> {
        if !self.head.ids_contains(card) {
            return Ok(None);
        }
        let column = self.column_of(card)?;
        Ok(Some(self.rules.sight.sees_place(Place::Card {
            column: column.as_deref(),
        })))
    }
}

/// A card one write moves into the queue's declared column: the card as that write read
/// it, the column it leaves and the column it enters. `outside` marks a card the write
/// this one lands inside moves itself: this write reads it there and writes nothing for it.
/// `with_ticket` marks a card that moves only because the card it is under entered the
/// column.
struct Entered {
    read: WorkNode,
    from: String,
    into: String,
    outside: bool,
    with_ticket: bool,
}

/// Whether `record` stands in a state its assignee has begun.
fn begun(rules: QueueRules<'_>, record: &AssignmentRecord) -> bool {
    rules
        .state_of(record)
        .is_some_and(|state| state.means == QueueStateMeans::Active)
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
/// longer on the board has not: nothing can say it finished. A duty has finished
/// in a finished state, and also while its card is in a releasing column, since
/// work waiting on it waits on that card's work being done, whoever moved it.
fn released(view: &View<'_>, blocker: &NodeId) -> Result<bool, WorkError> {
    let (head, queue) = (view.head, view.rules.queue);
    let card_released = |card: &NodeId| -> Result<bool, WorkError> {
        if !head.ids_contains(card) {
            return Ok(false);
        }
        Ok(view
            .column_of(card)?
            .is_some_and(|column| queue.released_columns.contains(&column)))
    };
    match WorkNodeKind::of_id(blocker) {
        Some(WorkNodeKind::Assignment) => {
            let Some(row) = view.rows.get(blocker) else {
                return Ok(false);
            };
            if queue
                .state(&row.record.state)
                .is_some_and(|s| s.means == QueueStateMeans::Finished)
            {
                return Ok(true);
            }
            card_released(&row.record.card)
        }
        Some(WorkNodeKind::Card) => card_released(blocker),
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

/// As [`sees_blocker`], for a read that must answer past a bad row: a blocker
/// whose own row, or whose card's row, cannot be read is out of sight. Such a
/// row cannot say which card its id would reveal, and its error names that
/// card, so neither is shown.
///
/// # Errors
/// Any failure that is not a row that cannot be read
/// ([`WorkError::is_row_failure`]).
pub(crate) fn sees_blocker_past_unreadable(
    sight: &Sight,
    head: &WorkHead,
    blocker: &NodeId,
) -> Result<bool, WorkError> {
    match sees_blocker(sight, head, blocker) {
        Err(error) if error.is_row_failure() => Ok(false),
        seen => seen,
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
        } else if WorkNodeKind::of_id(blocker) == Some(WorkNodeKind::Assignment)
            && !view.rows.contains_key(blocker)
        {
            // A push goes on past a row it cannot read, and names it when it ends.
            // That row cannot say it finished, nor which card its id may reveal.
            out_of_sight += 1;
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
    let column = view.column_of(&record.card)?;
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

/// Whether `card` is archived or in a column that releases or settles work, as this view
/// leaves it. A card the view does not hold is judged closed: what cannot be read cannot say
/// it is open, so nothing under it is started.
fn closed(view: &View<'_>, card: &NodeId) -> Result<bool, WorkError> {
    if !view.head.ids_contains(card) {
        return Ok(true);
    }
    if view.head.node(card)?.archived {
        return Ok(true);
    }
    Ok(view.column_of(card)?.is_some_and(|column| {
        view.rules.queue.released_columns.contains(&column)
            || view.rules.settled.settled_columns.contains(&column)
    }))
}

/// Whether a release that freed `record` moves its card into the queue's declared column:
/// the row waits to start, a line can reach its assignee, it has a place in the queue and
/// nothing it waits on is open, and its card is on the board, not archived, in the reader's
/// sight, and in a column that neither releases nor settles work nor waits on the person
/// (declared `needs_human`): a card there is the person's to move once he has answered. A
/// card already in the declared column is left where it is by [`QueueWrite::enter`].
fn frees_its_card(view: &View<'_>, record: &AssignmentRecord) -> Result<bool, WorkError> {
    let rules = view.rules;
    if rules.state_of(record).map(|state| state.means) != Some(QueueStateMeans::Waiting)
        || record
            .assignee
            .as_deref()
            .is_none_or(|who| rules.is_queue_name(who))
        || record.rank.is_none()
        || !view.head.ids_contains(&record.card)
        || view.head.node(&record.card)?.archived
        || view.sees_card(&record.card)? != Some(true)
    {
        return Ok(false);
    }
    let Some(column) = view.column_of(&record.card)? else {
        return Ok(false);
    };
    if rules.queue.released_columns.contains(&column)
        || rules.settled.settled_columns.contains(&column)
        || rules.columns.needs_human(&column)
    {
        return Ok(false);
    }
    Ok(open_blockers(view, record)?.is_none())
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

/// What a row does to the call judging it when a card it stands on or waits on
/// cannot be read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BadCard {
    /// The call fails: a read of the queue says what is wrong.
    Fails,
    /// The row is passed over as it stands: it is neither free nor stopped,
    /// so nothing is handed over or spent for it, and a write goes on for
    /// every other row. Its error names the card, which may be private, so it
    /// is not said. Only a row that cannot be read is passed over
    /// ([`WorkError::is_row_failure`]); any other error fails the call.
    PassedOver,
}

impl BadCard {
    /// `judged`, or `None` when this row is passed over.
    fn judge<T>(self, judged: Result<T, WorkError>) -> Result<Option<T>, WorkError> {
        match judged {
            Ok(judged) => Ok(Some(judged)),
            Err(error) if self == Self::PassedOver && error.is_row_failure() => Ok(None),
            Err(error) => Err(error),
        }
    }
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
/// holds nothing back. A row on a card gone from out of sight is not told apart here,
/// since that takes the card's history: it can only wait, so what is owed goes the same
/// way, and [`WorkGraph::without_rows_gone_from_sight`] takes it out of what is read.
/// A row judged past a card that cannot be read goes as `bad` says. A row so
/// passed over that was told or begun may still be in its agent's hands, so
/// nothing more is handed to that agent while it stands.
fn next_among(view: &View<'_>, who: &str, bad: BadCard) -> Result<NextWork, WorkError> {
    let in_hand = |assignment: &Assignment| {
        assignment.record.offer.is_some() || assignment.record.started_by.is_some()
    };
    let mut held = false;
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
        let Some(seen) = bad.judge(view.sees_card(&assignment.record.card))? else {
            held |= in_hand(assignment);
            continue;
        };
        if seen == Some(false) {
            continue;
        }
        own.push(assignment.clone());
    }
    own.sort_by_key(queue_order);
    let mut next = None;
    let mut waiting = Vec::new();
    for assignment in own {
        let Some(wait) = bad.judge(wait_of(view, &assignment))? else {
            held |= in_hand(&assignment);
            continue;
        };
        match wait {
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
        Some(assignment) if !held => NextWork::Next(assignment),
        _ => NextWork::Waiting(waiting),
    })
}

/// Whether `rows` alone leave `who` anything [`QueueWrite::owed`] could pick. It may
/// say yes to work its place stops, and never no to work that is owed, so a session
/// it says no to pays for nothing more on a look.
fn could_be_owed(rules: QueueRules<'_>, who: &str, rows: &[Assignment]) -> bool {
    let own: Vec<&AssignmentRecord> = rows
        .iter()
        .map(|row| &row.record)
        .filter(|record| {
            record
                .assignee
                .as_deref()
                .is_some_and(|name| rules.same(name, who))
        })
        .collect();
    let told = own.iter().filter(|record| record.offer.is_some()).count();
    own.iter().any(|record| {
        record.rank.is_some()
            && match rules.state_of(record).map(|state| state.means) {
                Some(QueueStateMeans::Waiting) => record.offer.is_none() || told > 1,
                Some(QueueStateMeans::Active) => {
                    record.offer.is_none()
                        && !record
                            .started_by
                            .as_deref()
                            .is_some_and(|by| rules.same(by, who))
                }
                _ => false,
            }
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

/// A row a write stopped while its holder ran it, on a card that holder may see.
struct Halted {
    session: String,
    card: NodeId,
    row: NodeId,
    why: String,
}

/// What [`QueueWrite::end`] did with one duty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DutyEnd {
    /// The write could not read it, so it stays open.
    Unread,
    /// It was finished already, so it was left as it is.
    AlreadyFinished,
    /// This write ends it.
    Ended,
}

/// What the queue's write after a card's delete did with the card's duties.
#[derive(Debug, Default)]
pub(crate) struct DeletedDuties {
    /// The duties it ended, in id order.
    pub(crate) ended: Vec<NodeId>,
    /// The duties already finished, left as they were, in id order.
    pub(crate) finished: Vec<NodeId>,
    /// The first row on the board that could not be read. Such a row is never
    /// ended and stops nothing else.
    pub(crate) unreadable: Option<WorkError>,
}

/// What one queue write lands: each changed row's old and new versions, and
/// what goes with them.
pub(crate) type WriteParts = (Vec<(WorkNode, WorkNode)>, Vec<Rider>);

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
    /// Each session whose work this write stopped, with the newest it knew of that
    /// work. Settling spends that offer, yet it is still the last that session heard,
    /// so what it heard of before that was passed over all the same.
    stopped: BTreeMap<String, Option<hylla_model::Snapshot>>,
    /// Who [`Self::hand_over_stopped`] tells to stop.
    halted: Vec<Halted>,
    /// Each card this write moves into the queue's declared column. Every view the write
    /// builds reads the card there.
    moves: BTreeMap<NodeId, Entered>,
    /// The cards this write moved itself, in the order it moved them.
    order: Vec<NodeId>,
    /// The cards whose children this write has judged, so a stored loop ends.
    looked: BTreeSet<NodeId>,
    /// Whether each card that only groups others, read by [`Self::read_grouping`] because
    /// this write's view does not hold it, is closed ([`closed`]). One that cannot be read
    /// is closed.
    grouping: BTreeMap<NodeId, bool>,
    /// Whether this write may move a card. A write that lands inside another card's own
    /// move leaves every other card where it is: the queue's write after that move moves
    /// what it freed.
    may_move: bool,
}

impl<'a> QueueWrite<'a> {
    pub(crate) fn new(
        graph: &'a WorkGraph,
        head: &'a WorkHead,
        rules: QueueRules<'a>,
    ) -> Result<Self, WorkError> {
        rules.check_writes_for_agents()?;
        let (write, unreadable) = Self::of_readable_rows(graph, head, rules);
        unreadable.into_iter().next().map_or(Ok(write), Err)
    }

    /// A write over every row that can be read, and why each other one cannot.
    /// A push takes this: one bad row must not keep work from every other
    /// agent, and the push says which row it went without.
    fn of_readable_rows(
        graph: &'a WorkGraph,
        head: &'a WorkHead,
        rules: QueueRules<'a>,
    ) -> (Self, Vec<WorkError>) {
        let mut rows = BTreeMap::new();
        let mut unreadable = Vec::new();
        for id in head.ids_of(WorkNodeKind::Assignment) {
            let read = head.node(&id);
            match read.and_then(|node| assignment_of(node.clone()).map(|_| node)) {
                Ok(node) => {
                    rows.insert(id, node);
                }
                Err(bad) => unreadable.push(bad),
            }
        }
        let write = Self {
            graph,
            head,
            rules,
            rows,
            touched: BTreeSet::new(),
            riders: Vec::new(),
            offered: Vec::new(),
            stopped: BTreeMap::new(),
            halted: Vec::new(),
            moves: BTreeMap::new(),
            order: Vec::new(),
            looked: BTreeSet::new(),
            grouping: BTreeMap::new(),
            may_move: true,
        };
        (write, unreadable)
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

    /// The column this write moves a freed card into: `None` when the write may move no
    /// card, when the queue declares no column, or when that column takes no card
    /// ([`QueueRules::moves_into_fault`]), so a release only hands over the work.
    fn target(&self) -> Option<&'a str> {
        if self.may_move && self.rules.moves_into_fault().is_none() {
            self.rules.queue.moves_into.as_deref()
        } else {
            None
        }
    }

    /// The board as this write leaves it, over `rows`, its own cards moved.
    fn view<'v>(&'v self, rows: &'v BTreeMap<NodeId, Assignment>) -> View<'v> {
        View {
            head: self.head,
            rules: self.rules,
            rows,
            entered: Some(&self.moves),
        }
    }

    /// The snapshot `id` landed at, when it is on the board.
    fn landed_at(&self, id: &NodeId) -> Option<hylla_model::Snapshot> {
        self.head
            .ids_contains(id)
            .then(|| self.head.version(id).ok())
            .flatten()
            .map(|version| version.window.snapshot_start)
    }

    /// The snapshot `row`'s offer's line landed at, when it is on the board.
    fn told_at(&self, row: &Assignment) -> Option<hylla_model::Snapshot> {
        self.landed_at(&row.record.offer.as_ref()?.line)
    }

    /// Spends the offer on every row that cannot be handed over now, and who
    /// started it: its assignee has read that it is stopped, so the event that
    /// frees it must tell them again. Each such assignee is owed its next work by
    /// [`Self::hand_over_stopped`], and is told to stop by it when the row was
    /// running: a row only waiting has not begun, and a late start is refused to its
    /// face. A card it may not see, or gone, cannot carry the line. Run before
    /// anything is handed over. A row whose card, or a card it waits on, cannot
    /// be read is left as it stands, as [`BadCard::PassedOver`] says.
    pub(crate) fn settle(&mut self) -> Result<(), WorkError> {
        let rows = self.assignments()?;
        let mut stopped = Vec::new();
        let mut halts = Vec::new();
        let mut knew_of = Vec::new();
        let view = self.view(&rows);
        for row in rows.values() {
            let record = &row.record;
            let runs = self.rules.state_of(record).is_some_and(|state| {
                matches!(
                    state.means,
                    QueueStateMeans::Waiting | QueueStateMeans::Active
                )
            });
            if !runs || (record.offer.is_none() && record.started_by.is_none()) {
                continue;
            }
            let judged = place_wait(&view, record).and_then(|wait| {
                wait.map(|wait| {
                    let seen = view.sees_card(&record.card)?;
                    Ok((wait, seen == Some(true)))
                })
                .transpose()
            });
            if let Some(Some((wait, seen))) = BadCard::PassedOver.judge(judged)? {
                stopped.push(row.id.clone());
                if let Some(assignee) = &record.assignee {
                    // An agent that began work knows it from then on, and a line
                    // deleted with its card can no longer say when it landed. The
                    // row's own version is at or after both.
                    let knew = self
                        .told_at(row)
                        .filter(|_| record.started_by.is_none())
                        .or_else(|| self.landed_at(&row.id));
                    let running = self
                        .rules
                        .state_of(record)
                        .is_some_and(|state| state.means == QueueStateMeans::Active);
                    if running && seen {
                        halts.push((&row.id, &record.card, assignee, wait.said()));
                    }
                    knew_of.push((self.rules.names.current(assignee).to_owned(), knew));
                }
            }
        }
        for (row, card, assignee, why) in halts {
            self.note_halted(row, card, assignee, why);
        }
        for (session, knew) in knew_of {
            let newest = self.stopped.entry(session).or_default();
            *newest = knew.max(*newest);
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

    /// Ends the duty `id`, whose card a delete just closed, in `finished`, as a
    /// finish does: a new version written as the queue, with its note, its stop and
    /// its start cleared, its offer and its ended-holder mark kept. A duty already
    /// finished, or one this write could not read, is left as it is, and the answer
    /// says which. Its assignee, when it was running or told of it, is noted as
    /// [`Self::settle`] notes a stop, so [`Self::hand_over_stopped`] hands it its next
    /// work: the delete ended that work without its word. Run before
    /// [`Self::settle`].
    pub(crate) fn end(
        &mut self,
        id: &NodeId,
        finished: &QueueState,
        at: &str,
    ) -> Result<DutyEnd, WorkError> {
        let Some(read) = self.rows.get(id).cloned() else {
            return Ok(DutyEnd::Unread);
        };
        let row = assignment_of(read.clone())?;
        let record = &row.record;
        let means = self.rules.state_of(record).map(|state| state.means);
        if means == Some(QueueStateMeans::Finished) {
            return Ok(DutyEnd::AlreadyFinished);
        }
        if matches!(
            means,
            Some(QueueStateMeans::Waiting | QueueStateMeans::Active)
        ) && (record.offer.is_some() || record.started_by.is_some())
            && let Some(assignee) = &record.assignee
        {
            let knew = self
                .told_at(&row)
                .filter(|_| record.started_by.is_none())
                .or_else(|| self.landed_at(&row.id));
            let session = self.rules.names.current(assignee).to_owned();
            let newest = self.stopped.entry(session).or_default();
            *newest = knew.max(*newest);
        }
        let mut next = read;
        if self.touched.insert(id.clone()) {
            next.author = Author::new(self.rules.queue.writes_as.as_str())?;
            next.uuid = Uuid::new_v4();
        }
        let record = next.assignment.as_mut().ok_or_else(|| WorkError::Corrupt {
            id: id.clone(),
            reason: "an assignment node carries no record".to_owned(),
        })?;
        record.state = finished.name.clone();
        record.note = None;
        record.held_by = None;
        record.started_by = None;
        record.at = at.to_owned();
        self.rows.insert(id.clone(), next);
        Ok(DutyEnd::Ended)
    }

    /// Notes that this write stopped `row`, running in `who`'s hands on `card`, for
    /// [`Self::hand_over_stopped`] to tell them. The caller has checked `who` may
    /// see `card`. `why` says nothing else: it carries only counts, a declared state
    /// and the visible card's own column, and a row's note is left out since it is
    /// the assignee's own words to its owner.
    pub(crate) fn note_halted(&mut self, row: &NodeId, card: &NodeId, who: &str, why: String) {
        self.halted.push(Halted {
            session: self.rules.names.current(who).to_owned(),
            card: card.clone(),
            row: row.clone(),
            why,
        });
    }

    /// What `who` does next, as this write would leave the board.
    fn next_of(&self, who: &str) -> Result<NextWork, WorkError> {
        let rows = self.assignments()?;
        next_among(&self.view(&rows), who, BadCard::PassedOver)
    }

    /// What `who` is owed a line about: what it does next when it was never
    /// told, when something else was the last it heard of, or when work was put
    /// in its hands while running and it did not start it itself.
    fn owed(&self, who: &str) -> Result<Option<Assignment>, WorkError> {
        let rows = self.assignments()?;
        Ok(
            match next_among(&self.view(&rows), who, BadCard::PassedOver)? {
                NextWork::Next(row) => {
                    let told = self.told_at(&row);
                    let passed_over = told.is_some_and(|told| {
                        self.stopped
                            .get(self.rules.names.current(who))
                            .copied()
                            .flatten()
                            .is_some_and(|at| at > told)
                            || rows.values().any(|other| {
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
            },
        )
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
            return Err(no_line_reaches(to));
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
    /// the assignment handed over. The queue's own name gets nothing, because no
    /// line can reach it, and one row like that must not fail another agent's write.
    pub(crate) fn hand_over(
        &mut self,
        who: &str,
        cause: &mut Cause,
    ) -> Result<Option<NodeId>, WorkError> {
        if !self.rules.queue.triggers.contains(&cause.trigger) || self.rules.is_queue_name(who) {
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
        let (lead, report_start) = if started {
            ("Work already started, now for", String::new())
        } else {
            ("Next work for", start_ask(self.rules.queue))
        };
        // A session pinned to one card reaches no queue tool, and its line
        // cannot know that, so it says what such a session does instead. It tells
        // the holder, because who caused the event may be a stranger to this work
        // or the queue itself, which no session hears.
        let line = self.line(
            &current,
            &chosen.record.card,
            format!(
                "{lead} {current}: {title}. Assignment {}, version {generation}. Call \
                 hylla_board_next to read it{report_start}. When it is done, move its card to \
                 Done with hylla_card_move: that finishes it. Report it finished instead on a \
                 standing card or one others still work on. A session without those tools \
                 tells {}.",
                chosen.id,
                self.rules.queue.escalation_name(self.rules.names)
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
    /// declared: it may be running it, and nothing else would stop it. The queue's
    /// own name cannot read a line, so it gets none and no event is written for it.
    pub(crate) fn moved_on(
        &mut self,
        old: &str,
        now: Option<&str>,
        card: &NodeId,
        cause: &mut Cause,
    ) -> Result<(), WorkError> {
        if !self.rules.queue.triggers.contains(&cause.trigger) || self.rules.is_queue_name(old) {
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

    /// Hands each session this write stopped work for what it does next, under
    /// `cause`, the declared event for it. Called after the write's own hand-overs,
    /// so a session they reached keeps their line and gets no second one. An offer
    /// spent here cannot stop its row twice, so a replay sends nothing.
    ///
    /// A session running a row that stopped is told so in the same write, beside any
    /// line about its next work, and nothing orders the two. That line is no handover:
    /// it touches no offer, so what is owed stays as it was, and it tells the holder,
    /// because who caused the event may be a stranger to this work or the queue itself.
    pub(crate) fn hand_over_stopped(&mut self, cause: &mut Cause) -> Result<(), WorkError> {
        if self.rules.queue.triggers.contains(&cause.trigger) {
            for halted in std::mem::take(&mut self.halted) {
                if self.rules.is_queue_name(&halted.session) {
                    continue;
                }
                let title = self.head.node(&halted.card)?.title.unwrap_or_default();
                let event = self.event_of(cause)?;
                // The line goes on the stopped card, so a declared delivery skip on that
                // card (archived, by the shipped row) holds it back: the session then
                // learns on its next queue call. Card
                // queue-stop-line-archived-undelivered-2026-11-05.
                self.line(
                    &halted.session,
                    &halted.card,
                    format!(
                        "Stop work on {title}: {}. Assignment {}. Call hylla_board_next for what \
                         you do next. A session without that tool tells {}.",
                        halted.why,
                        halted.row,
                        self.rules.queue.escalation_name(self.rules.names)
                    ),
                    event,
                )?;
            }
        }
        let sessions: Vec<String> = self.stopped.keys().cloned().collect();
        for who in sessions {
            self.hand_over(&who, cause)?;
        }
        Ok(())
    }

    /// Hands over what each agent `node` held does next: an agent waiting on
    /// `node` once it has finished, an agent waiting on a duty on `node` that the
    /// card's place has released, and any agent whose work is on `node`, wherever
    /// that card went or if it is gone. Its place holds that work just as a blocker
    /// does, and a card arriving or leaving may change what comes next. What each
    /// is owed decides the line, so a release said twice sends one, and work stopped
    /// where it stands is never what it is told of.
    ///
    /// A row this release leaves waiting on nothing open moves its card into the queue's
    /// declared column, when `cause`'s event is declared and [`frees_its_card`] says so,
    /// and every agent with work on a card so moved is handed what it does next. Before such
    /// a card moves, the cards under it that only group others are read, one read per level,
    /// as [`Self::read_grouping`] says.
    ///
    /// A session whose own write released its own row's card made that stop itself, so
    /// it gets no stop line for that row. It still hears of its next work.
    ///
    /// # Errors
    /// A malformed row; storage failure.
    pub(crate) async fn release(
        &mut self,
        node: &NodeId,
        cause: &mut Cause,
    ) -> Result<(), WorkError> {
        let rules = self.rules;
        self.halted
            .retain(|halted| halted.card != *node || !rules.same(&halted.session, &cause.by));
        let rows = self.assignments()?;
        let moving = self.target().is_some() && rules.queue.triggers.contains(&cause.trigger);
        let mut held: Vec<String> = Vec::new();
        let mut entering: Vec<NodeId> = Vec::new();
        {
            let view = self.view(&rows);
            // A card that cannot be read cannot say it finished.
            let finished = BadCard::PassedOver
                .judge(released(&view, node))?
                .unwrap_or(false);
            // A duty on `node` that its card's place has released frees what waits on it.
            let mut freed = Vec::new();
            for row in rows.values().filter(|row| row.record.card == *node) {
                if BadCard::PassedOver
                    .judge(released(&view, &row.id))?
                    .unwrap_or(false)
                {
                    freed.push(row.id.clone());
                }
            }
            for row in rows.values() {
                let record = &row.record;
                let waits_on_released = (finished && record.blocked_by.contains(node))
                    || record.blocked_by.iter().any(|b| freed.contains(b));
                // A card the event moved itself stands where it was put: the release of
                // its own finished duties does not move it back.
                if waits_on_released
                    && moving
                    && record.card != *node
                    && !entering.contains(&record.card)
                    && BadCard::PassedOver
                        .judge(frees_its_card(&view, record))?
                        .unwrap_or(false)
                {
                    entering.push(record.card.clone());
                }
                let Some(assignee) = &record.assignee else {
                    continue;
                };
                if waits_on_released || record.card == *node {
                    let current = rules.names.current(assignee).to_owned();
                    if !held.contains(&current) {
                        held.push(current);
                    }
                }
            }
        }
        self.read_grouping(&entering).await?;
        for card in &entering {
            self.enter(card, false)?;
        }
        self.holders_of_moved(&rows, &mut held);
        for who in held {
            self.hand_over(&who, cause)?;
        }
        Ok(())
    }

    /// Adds to `held`, once each, every session with work on a card this write moves. A
    /// card's place holds the work on it, so each of them may have something new to do.
    fn holders_of_moved(&self, rows: &BTreeMap<NodeId, Assignment>, held: &mut Vec<String>) {
        for record in rows.values().map(|row| &row.record) {
            if let Some(assignee) = &record.assignee
                && self
                    .moves
                    .get(&record.card)
                    .is_some_and(|entered| !entered.outside)
            {
                let current = self.rules.names.current(assignee).to_owned();
                if !held.contains(&current) {
                    held.push(current);
                }
            }
        }
    }

    /// Moves `card` into the queue's declared column in this write, written as the queue's
    /// own name, unless this write may move no card, the queue declares no column or one that
    /// takes no card, or the card is in that column already. `with_ticket` says the card
    /// moves only because the card it is under entered the column, which its thread line
    /// says. From then on, every view this write builds reads the card there. The card is not
    /// given a place in its new column, so it arrives on top. A card it moves takes the free
    /// cards under it along, as [`Self::enter_children`] says.
    ///
    /// # Errors
    /// A malformed row.
    fn enter(&mut self, card: &NodeId, with_ticket: bool) -> Result<(), WorkError> {
        let Some(into) = self.target() else {
            return Ok(());
        };
        if self.moves.contains_key(card) {
            return Ok(());
        }
        let read = self.head.node(card)?;
        let Some(from) = read.column.clone() else {
            return Ok(());
        };
        if from == into {
            return Ok(());
        }
        let into = into.to_owned();
        self.moves.insert(
            card.clone(),
            Entered {
                read,
                from,
                into,
                outside: false,
                with_ticket,
            },
        );
        self.order.push(card.clone());
        self.descend(card)?;
        Ok(())
    }

    /// Moves into the queue's declared column every free card under `parent`, at any
    /// depth, and answers them in the order they moved. A card under it with work on it
    /// moves when one of its rows is free, as [`frees_its_card`] says, and takes the free
    /// cards under it along. A card with no work on it only groups others: it stays where
    /// it is, and the cards under it are judged the same way, unless it is archived or in a
    /// column that releases or settles work, since work under a closed card is not started
    /// by the card above it ([`Self::grouping_closed`]). Any other card stays, with
    /// everything under it. Only the cards this write's view holds, and the grouping cards
    /// [`Self::read_grouping`] read, are judged.
    ///
    /// # Errors
    /// A malformed row.
    pub(crate) fn enter_children(&mut self, parent: &NodeId) -> Result<Vec<NodeId>, WorkError> {
        let start = self.order.len();
        self.descend(parent)?;
        Ok(self.order[start..].to_vec())
    }

    /// The step of [`Self::enter_children`] under one card, judged once per write.
    fn descend(&mut self, parent: &NodeId) -> Result<(), WorkError> {
        if self.target().is_none() || !self.looked.insert(parent.clone()) {
            return Ok(());
        }
        let rows = self.assignments()?;
        let mut free = Vec::new();
        let mut grouping = Vec::new();
        {
            let view = self.view(&rows);
            for child in self.head.sources_into(parent, WorkEdgeKind::ChildOf) {
                let mut has_work = false;
                let mut frees = false;
                for row in rows.values().filter(|row| row.record.card == child) {
                    has_work = true;
                    frees |= BadCard::PassedOver
                        .judge(frees_its_card(&view, &row.record))?
                        .unwrap_or(false);
                }
                if frees {
                    free.push(child);
                } else if !has_work && !self.grouping_closed(&view, &child)? {
                    grouping.push(child);
                }
            }
        }
        for child in &free {
            self.enter(child, true)?;
        }
        for card in &grouping {
            self.descend(card)?;
        }
        Ok(())
    }

    /// Whether the walk under a ticket stops at `card`, which only groups others: as
    /// [`closed`] judges it on this write's view, or on the read [`Self::read_grouping`] made
    /// of it. A card that cannot be read is passed over as closed: nothing under it moves,
    /// and the rest of the walk goes on.
    ///
    /// # Errors
    /// Any failure other than a card that cannot be read.
    fn grouping_closed(&self, view: &View<'_>, card: &NodeId) -> Result<bool, WorkError> {
        if let Some(closed) = self.grouping.get(card) {
            return Ok(*closed);
        }
        Ok(BadCard::PassedOver
            .judge(closed(view, card))?
            .unwrap_or(true))
    }

    /// Reads, at this write's pin, each card that only groups others under `roots`, at any
    /// depth, that this write's view does not hold, so [`Self::descend`] judges it as a
    /// person's move of the ticket does. The queue's view holds the edges above every card
    /// with work, but not the grouping cards' own rows. One read per level that has such a
    /// card, none when no root has a card under it; a closed one is not looked under.
    ///
    /// # Errors
    /// Storage failure.
    async fn read_grouping(&mut self, roots: &[NodeId]) -> Result<(), WorkError> {
        let mut seen: BTreeSet<NodeId> = roots.iter().cloned().collect();
        let mut level = roots.to_vec();
        while !level.is_empty() {
            let mut next = Vec::new();
            let mut unread = Vec::new();
            for parent in &level {
                for child in self.head.sources_into(parent, WorkEdgeKind::ChildOf) {
                    if !seen.insert(child.clone()) {
                        continue;
                    }
                    let has_work = self.rows.values().any(|row| {
                        row.assignment
                            .as_ref()
                            .is_some_and(|record| record.card == child)
                    });
                    if has_work || self.head.ids_contains(&child) {
                        next.push(child);
                    } else {
                        unread.push(child);
                    }
                }
            }
            if !unread.is_empty() {
                let read = self
                    .graph
                    .grouping_cards_at(&unread, self.head.at())
                    .await?;
                let rows = BTreeMap::new();
                let view = View {
                    head: &read,
                    rules: self.rules,
                    rows: &rows,
                    entered: None,
                };
                for child in unread {
                    let shut = BadCard::PassedOver
                        .judge(closed(&view, &child))?
                        .unwrap_or(true);
                    if !shut {
                        next.push(child.clone());
                    }
                    self.grouping.insert(child, shut);
                }
            }
            level = next;
        }
        Ok(())
    }

    /// Reads `card` in `into` from now on, as the write this one lands inside moves it
    /// there. This write writes nothing for that move.
    ///
    /// # Errors
    /// A card this write's view does not hold, or a malformed one.
    pub(crate) fn moved_outside(&mut self, card: &NodeId, into: &str) -> Result<(), WorkError> {
        let read = self.head.node(card)?;
        let from = read.column.clone().unwrap_or_default();
        self.moves.insert(
            card.clone(),
            Entered {
                read,
                from,
                into: into.to_owned(),
                outside: true,
                with_ticket: false,
            },
        );
        Ok(())
    }

    /// Hands every agent with work on a card this write moves what it does next under
    /// `cause`, by the rule every event uses.
    ///
    /// # Errors
    /// As [`Self::hand_over`].
    pub(crate) fn hand_over_moved(&mut self, cause: &mut Cause) -> Result<(), WorkError> {
        let rows = self.assignments()?;
        let mut held = Vec::new();
        self.holders_of_moved(&rows, &mut held);
        for who in held {
            self.hand_over(&who, cause)?;
        }
        Ok(())
    }

    /// The node of the column this write moves cards into, read now, when it moves any: the
    /// write lands with it, so a removal of that column refuses the write. `None` for a
    /// write that moves no card, which then waits on no column.
    ///
    /// # Errors
    /// [`WorkError::ColumnGoing`] while a removal is taking that column; a stored name no
    /// write could have made; a malformed row or storage failure.
    pub(crate) async fn target_guard(&self) -> Result<Option<ColumnGuard>, WorkError> {
        let Some(entered) = self.moves.values().find(|entered| !entered.outside) else {
            return Ok(None);
        };
        let declared = self.rules.columns.declared()?;
        let guard = self.graph.column_guard(&entered.into, &declared).await?;
        Ok(Some(guard))
    }

    /// Hands over what `who`'s report of `id`, already placed in this write in a
    /// state that `means` so, leaves to do: settles the queue, hands `who` its next
    /// work when the report finished or stopped `id`, and releases what waited on a
    /// finished `id`. `source` is the report's own version, which each line names.
    /// Answers the cause of the release, for [`Self::hand_over_stopped`] to run
    /// once every report of this write is placed and followed.
    pub(crate) async fn follow_report(
        &mut self,
        id: &NodeId,
        who: &str,
        means: QueueStateMeans,
        source: QueueEventSource,
    ) -> Result<Cause, WorkError> {
        self.settle()?;
        if matches!(means, QueueStateMeans::Finished | QueueStateMeans::Held) {
            let mut stopped = Cause::new(QueueTrigger::Finished, who, Some(source.clone()));
            self.hand_over(who, &mut stopped)?;
        }
        let mut freed = Cause::new(QueueTrigger::Released, who, Some(source));
        if means == QueueStateMeans::Finished {
            self.release(id, &mut freed).await?;
        }
        Ok(freed)
    }

    /// Every row this write changed that is already on the board, as its
    /// old and new versions, with what goes with them. A row new with this
    /// write is its caller's to create.
    ///
    /// Each card the write moves is among them, written as the queue's own name, with its
    /// change line, sent to no one. The caller lands them beside
    /// [`Self::target_guard`]'s node.
    pub(crate) fn into_parts(self) -> Result<WriteParts, WorkError> {
        let mut revisions = Vec::new();
        for id in &self.touched {
            if self.head.ids_contains(id) {
                revisions.push((self.head.node(id)?, self.row(id)?));
            }
        }
        let mut riders = self.riders;
        let (queue, columns) = (self.rules.queue, self.rules.columns);
        for (card, entered) in self
            .moves
            .into_iter()
            .filter(|(_, entered)| !entered.outside)
        {
            let writer = Author::new(queue.writes_as.as_str())?;
            let mut next = entered.read.clone();
            next.column = Some(entered.into.clone());
            next.author = writer.clone();
            next.uuid = Uuid::new_v4();
            revisions.push((entered.read, next));
            let (from, into) = (columns.shown(&entered.from), columns.shown(&entered.into));
            let line = ChangeLine {
                author: writer,
                body: if entered.with_ticket {
                    format!("Moved from {from} to {into}: its ticket moved to {into}.")
                } else {
                    format!("Moved from {from} to {into}: nothing it waits on is open.")
                },
                change: BoardChange::Moved {
                    from: entered.from,
                    to: entered.into,
                    position: None,
                    revealed: false,
                    concealed: false,
                },
                to: Vec::new(),
            };
            riders.push(self.graph.change_rider(&card, line)?);
        }
        Ok((revisions, riders))
    }

    /// Lands this write, answering each assignment it handed over. A write that moves a
    /// card lands with the node of the column it moves into.
    async fn land(self) -> Result<Vec<Assignment>, WorkError> {
        let graph = self.graph;
        let mut offered = Vec::new();
        for id in &self.offered {
            offered.push(assignment_of(self.row(id)?)?);
        }
        let guard = self.target_guard().await?;
        let writer = Author::new(self.rules.queue.writes_as.as_str())?;
        let (revisions, riders) = self.into_parts()?;
        if !revisions.is_empty() || !riders.is_empty() {
            graph
                .land_revisions(
                    revisions,
                    riders,
                    None,
                    guard.as_ref().map(|guard| (guard, &writer)),
                )
                .await?;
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
        let head = self.queue_view(&[]).await?;
        let rows = assignments_in(&head)?;
        let next = next_among(
            &View {
                head: &head,
                rules,
                rows: &rows,
                entered: None,
            },
            who,
            BadCard::Fails,
        )?;
        self.without_rows_gone_from_sight(next, &head, rules).await
    }

    /// The row each of `who` is on now, from one queue view, beside that view: the
    /// [`NextWork::Current`] [`Self::queue_next`] answers for that name, else `None`. A
    /// row that cannot be read fails the call, as it fails `queue_next`. The step
    /// `queue_next` ends with changes only a waiting answer, so it is not taken here.
    ///
    /// # Errors
    /// A malformed row or storage failure.
    pub(crate) async fn current_rows(
        &self,
        who: &[String],
        rules: QueueRules<'_>,
    ) -> Result<(WorkHead, Vec<Option<Assignment>>), WorkError> {
        let head = self.queue_view(&[]).await?;
        let rows = assignments_in(&head)?;
        let view = View {
            head: &head,
            rules,
            rows: &rows,
            entered: None,
        };
        let current = who
            .iter()
            .map(|name| -> Result<Option<Assignment>, WorkError> {
                Ok(match next_among(&view, name, BadCard::Fails)? {
                    NextWork::Current(row) => Some(row),
                    NextWork::Next(_) | NextWork::Waiting(_) => None,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok((head, current))
    }

    /// `next` with no row on a card deleted from a column `rules`'s sight may not see.
    /// Such a row's id, duty and note would name what the reader may no longer read,
    /// and the queue's holder ends it by a handle, so its assignee needs none of them.
    /// A card gone stops all work on it, so only a waiting row can be one. A row its
    /// assignee already began stays: that session holds its key, and hiding it would
    /// leave it no word to stop and no way to say it finished.
    async fn without_rows_gone_from_sight(
        &self,
        next: NextWork,
        head: &WorkHead,
        rules: QueueRules<'_>,
    ) -> Result<NextWork, WorkError> {
        let NextWork::Waiting(rows) = next else {
            return Ok(next);
        };
        let hidden = self
            .cards_gone_out_of_sight(head, rows.iter().map(|(row, _)| &row.record.card), rules)
            .await?;
        Ok(NextWork::Waiting(
            rows.into_iter()
                .filter(|(row, _)| !hidden.contains(&row.record.card) || begun(rules, &row.record))
                .collect(),
        ))
    }

    /// Every assignment row at one mark, with what the queue's rules read of them and
    /// of `named`: each row's card, blockers and last line, and a question's card. A
    /// rule reads the same answer here as on a whole head, without paying for the
    /// board's comments and every other card.
    ///
    /// # Errors
    /// Storage failure. A row that cannot be read fails whoever reads that row.
    pub async fn queue_view(&self, named: &[NodeId]) -> Result<WorkHead, WorkError> {
        let (at, stored) = self.pinned_assignment_nodes().await?;
        self.queue_view_of(stored, named, at).await
    }

    /// [`queue_view`](Self::queue_view) over `stored`, the rows the caller read at `at`.
    /// It holds the edge above each card it holds, at any depth, as
    /// [`narrow_head_up`](Self::narrow_head_up) says.
    pub(crate) async fn queue_view_of(
        &self,
        stored: Vec<hylla_model::Node>,
        named: &[NodeId],
        at: hylla_model::Snapshot,
    ) -> Result<WorkHead, WorkError> {
        let mut facts: BTreeSet<NodeId> = named.iter().cloned().collect();
        for node in &stored {
            if let Ok(row) = crate::decode(node).and_then(assignment_of) {
                facts.insert(row.record.card);
                facts.extend(row.record.blocked_by);
                facts.extend(row.record.offer.map(|offer| offer.line));
            }
        }
        self.narrow_head_up(stored, facts.into_iter().collect(), at)
            .await
    }

    /// What event `id` recorded, as a line's `caused_by` edge or an offer names
    /// it. Its source goes by what `sight` may be told now, not at the event: a card
    /// can turn private later, and one gone cannot prove it was not.
    ///
    /// # Errors
    /// [`WorkError::WrongKind`] when `id` is not an event; a missing node; a
    /// malformed row or storage failure.
    pub async fn queue_event(&self, id: &NodeId, sight: &Sight) -> Result<QueueEvent, WorkError> {
        let node = self.read_node(id).await?;
        let found = node.kind;
        let mut event = node.queue_event.ok_or_else(|| WorkError::WrongKind {
            id: id.clone(),
            expected: WorkNodeKind::QueueEvent,
            found,
        })?;
        if let Some(source) = &event.source {
            let head = self.queue_view(std::slice::from_ref(&source.node)).await?;
            if !sees_blocker(sight, &head, &source.node)? {
                event.source = None;
            }
        }
        Ok(event)
    }

    /// `who` says it is free: it is told what it does next, and that work is
    /// handed over unless the queue declares this event hands out nothing, or
    /// it was handed over already. A row of `who`'s on a card that cannot be
    /// read, or waiting on one, is left out of the answer; [`Self::queue_next`]
    /// fails on it.
    ///
    /// # Errors
    /// [`WorkError::Drift`] when a rival write changed the assignment, for the
    /// caller to ask again; [`WorkError::BadAssignment`] when `who` means the queue's
    /// own name and is owed work, as it can never read that line, or for a person's
    /// sight; a malformed row other than such a card's, or a storage failure.
    pub async fn queue_available(
        &self,
        who: &str,
        rules: QueueRules<'_>,
    ) -> Result<NextWork, WorkError> {
        self.queue_available_after_read(who, rules, || std::future::ready(()))
            .await
    }

    /// [`queue_available`](Self::queue_available), with `after_read` run once, after
    /// the read and before the write lands: where a rival can land unseen by that read.
    async fn queue_available_after_read<F, Fut>(
        &self,
        who: &str,
        rules: QueueRules<'_>,
        after_read: F,
    ) -> Result<NextWork, WorkError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let head = self.queue_view(&[]).await?;
        let mut write = QueueWrite::new(self, &head, rules)?;
        write.settle()?;
        let next = self
            .without_rows_gone_from_sight(write.next_of(who)?, &head, rules)
            .await?;
        if rules.is_queue_name(who)
            && rules.queue.triggers.contains(&QueueTrigger::Available)
            && write.owed(who)?.is_some()
        {
            return Err(no_line_reaches(who));
        }
        let mut cause = Cause::new(QueueTrigger::Available, rules.names.current(who), None);
        let own = write.hand_over(who, &mut cause)?;
        let mut stopped = Cause::new(QueueTrigger::Released, rules.names.current(who), None);
        write.hand_over_stopped(&mut stopped)?;
        after_read().await;
        let offered = write.land().await?;
        let own = offered
            .into_iter()
            .find(|row| own.as_ref() == Some(&row.id));
        Ok(match (next, own) {
            (NextWork::Next(_), Some(row)) => NextWork::Next(row),
            (NextWork::Current(_), Some(row)) => NextWork::Current(row),
            (read, _) => read,
        })
    }

    /// A session's own serve looks for work the session is owed, and hands it over
    /// under the declared event: a push that failed or a stop since spent leaves a row
    /// with no offer, which nothing else would tell its assignee of. Answers the
    /// assignment handed over. A line lost after it landed left its offer standing, so
    /// a look tells it no more; a channel's replay of what was not acknowledged does.
    ///
    /// Each serve does this on a timer, so a look with nothing owed reads the
    /// assignment rows, at most what those rows point at, and no head, and writes
    /// nothing. A row truly owed is decided again before anything lands, on a view
    /// pinned at one mark and limited to what `who` holds. It settles nothing: a stop
    /// this look did not cause stays for the write that does touch that row. An
    /// undeclared event and the queue's own name, which no line can reach, get nothing.
    ///
    /// A write can anchor only the rows it revises, and a look must not make a new
    /// version of a card. So a card moving away, or its column turning private, between
    /// the look's read and its landing leaves an offer and a line on work that cannot
    /// be handed over. The next write touching that row spends the offer. If the card
    /// moves back first, no second line goes, and `hylla_board_holes` shows the row as
    /// not started once its quiet time has passed.
    ///
    /// # Errors
    /// [`WorkError::Drift`] when rival writes outlasted the declared wait;
    /// [`WorkError::BadAssignment`] for a person's sight; a malformed row of what the
    /// rule reads; storage failure. [`WorkError::Corrupt`] naming a row that cannot be
    /// read, after everything else this look owes has landed.
    pub async fn queue_owed_check(
        &self,
        who: &str,
        rules: QueueRules<'_>,
    ) -> Result<Option<Assignment>, WorkError> {
        self.queue_owed_check_after_read(who, rules, || std::future::ready(()))
            .await
    }

    /// [`queue_owed_check`](Self::queue_owed_check), with `after_read` run once, after
    /// the first attempt's read and before it lands: where a rival can land unseen by
    /// that read.
    async fn queue_owed_check_after_read<F, Fut>(
        &self,
        who: &str,
        rules: QueueRules<'_>,
        after_read: F,
    ) -> Result<Option<Assignment>, WorkError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        rules.check_writes_for_agents()?;
        if !rules.queue.triggers.contains(&QueueTrigger::OwedCheck) || rules.is_queue_name(who) {
            return Ok(None);
        }
        let stored = self.assignment_nodes().await?;
        let mut rows = Vec::new();
        let mut unreadable = Vec::new();
        for node in &stored {
            match crate::decode(node).and_then(assignment_of) {
                Ok(row) => rows.push(row),
                Err(bad) => unreadable.push(bad),
            }
        }
        let mut handed = None;
        if could_be_owed(rules, who, &rows)
            && self.owed_on_narrow_view(who, rules, stored, &rows).await?
        {
            let retry = WriteRetry::new(self.lock);
            let mut after_read = Some(after_read);
            handed = loop {
                match self.queue_owed_once(who, rules, after_read.take()).await {
                    Err(WorkError::Drift { .. }) if retry.again() => {}
                    other => break other?,
                }
            };
        }
        unreadable.into_iter().next().map_or(Ok(handed), Err)
    }

    /// The owed rule itself, over only what it reads about `who`.
    async fn owed_on_narrow_view(
        &self,
        who: &str,
        rules: QueueRules<'_>,
        stored: Vec<hylla_model::Node>,
        rows: &[Assignment],
    ) -> Result<bool, WorkError> {
        // These rows were read before this mark, so this answer is only a hint, and
        // the write decides again at a mark of its own.
        let at = self.high_water().await?;
        let view = self.narrow_view(who, rules, stored, rows, at).await?;
        let (write, _) = QueueWrite::of_readable_rows(self, &view, rules);
        Ok(write.owed(who)?.is_some())
    }

    /// A view of the assignment rows in `stored`, and the cards, blockers and last
    /// lines of the `rows` that `who` holds, with the card of each duty they wait
    /// on, since that card's place can release the duty.
    async fn narrow_view(
        &self,
        who: &str,
        rules: QueueRules<'_>,
        stored: Vec<hylla_model::Node>,
        rows: &[Assignment],
        at: hylla_model::Snapshot,
    ) -> Result<WorkHead, WorkError> {
        let mut facts = BTreeSet::new();
        for row in rows.iter().filter(|row| {
            row.record
                .assignee
                .as_deref()
                .is_some_and(|name| rules.same(name, who))
        }) {
            facts.insert(row.record.card.clone());
            facts.extend(
                row.record
                    .blocked_by
                    .iter()
                    .filter(|blocker| {
                        WorkNodeKind::of_id(blocker) != Some(WorkNodeKind::Assignment)
                    })
                    .cloned(),
            );
            facts.extend(row.record.offer.iter().map(|offer| offer.line.clone()));
            facts.extend(
                rows.iter()
                    .filter(|blocker| row.record.blocked_by.contains(&blocker.id))
                    .map(|blocker| blocker.record.card.clone()),
            );
        }
        self.narrow_head(stored, facts.into_iter().collect(), at)
            .await
    }

    async fn queue_owed_once<F, Fut>(
        &self,
        who: &str,
        rules: QueueRules<'_>,
        after_read: Option<F>,
    ) -> Result<Option<Assignment>, WorkError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let (at, stored) = self.pinned_assignment_nodes().await?;
        let rows: Vec<Assignment> = stored
            .iter()
            .filter_map(|node| crate::decode(node).and_then(assignment_of).ok())
            .collect();
        let head = self.narrow_view(who, rules, stored, &rows, at).await?;
        let (mut write, _) = QueueWrite::of_readable_rows(self, &head, rules);
        let mut cause = Cause::new(QueueTrigger::OwedCheck, rules.names.current(who), None);
        write.hand_over(who, &mut cause)?;
        if let Some(after_read) = after_read {
            after_read().await;
        }
        Ok(write.land().await?.pop())
    }

    /// Hands over what `blocker` released, once the write that released it has
    /// landed: a card moved to a releasing column, a card with work on it moved,
    /// archived, restored or deleted, or a question answered or deleted. Each
    /// agent it held is handed what it does next, in one write; a call made twice
    /// writes nothing. Work the same write left stopped has its offer spent,
    /// whatever the queue declares, so what frees it later tells its agent, and
    /// its agent is handed its next work when the queue declares that event. A
    /// failure leaves each of them to be handed its work by the next write that
    /// settles.
    /// Answers each assignment handed over.
    ///
    /// A write can only change the rows on `blocker` or waiting on it, so when
    /// there are none this reads the assignment rows alone and writes nothing:
    /// most moves and answers touch no work, and each one pays for this. So every
    /// board write that can stop work releases what it wrote: a move, an archive
    /// and a restore, an answer, a delete. A stop no board write makes, such as a
    /// column redeclared, keeps its offer until a write touching that row, and a
    /// row free again by then keeps its offer unspent. A column turning public or
    /// private is one of those: a row it brings into sight reads at once, and its line
    /// comes with its assignee's next event or its serve's next look.
    ///
    /// A session running work this write stopped is told so too, when the queue
    /// declares this event, unless `by` means that session and `blocker` is that
    /// work's own card, and that line is not among the assignments answered.
    ///
    /// # Errors
    /// [`WorkError::Drift`] when rival writes outlasted the declared wait;
    /// [`WorkError::BadAssignment`] for a person's sight; storage
    /// failure. [`WorkError::Corrupt`] naming a row that cannot be read, after
    /// everything else this release owes has landed.
    pub async fn queue_released(
        &self,
        blocker: &NodeId,
        by: &str,
        rules: QueueRules<'_>,
    ) -> Result<Vec<Assignment>, WorkError> {
        self.queue_released_moving(blocker, by, rules, true).await
    }

    /// As [`Self::queue_released`], moving a card only when `moves` holds. `moves` is
    /// false for an event that did not itself release `blocker`, such as an archive or a
    /// move between columns that release nothing: what it frees was freed before, so a card
    /// a person moved since then stays where he put it.
    ///
    /// # Errors
    /// As [`Self::queue_released`].
    pub(crate) async fn queue_released_moving(
        &self,
        blocker: &NodeId,
        by: &str,
        rules: QueueRules<'_>,
        moves: bool,
    ) -> Result<Vec<Assignment>, WorkError> {
        let retry = WriteRetry::new(self.lock);
        loop {
            match self.queue_released_once(blocker, by, rules, moves).await {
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
        moves: bool,
    ) -> Result<Vec<Assignment>, WorkError> {
        rules.check_writes_for_agents()?;
        // A row waiting on a duty on `blocker` is reached through that duty's own row,
        // which stands on `blocker`, so it touches it too.
        let mut touches = false;
        let mut unreadable = Vec::new();
        for row in self.assignment_rows().await? {
            match row {
                Ok(row) => {
                    touches |=
                        row.record.card == *blocker || row.record.blocked_by.contains(blocker);
                }
                Err(bad) => unreadable.push(bad),
            }
        }
        if !touches {
            return unreadable.into_iter().next().map_or(Ok(Vec::new()), Err);
        }
        let head = self.queue_view(std::slice::from_ref(blocker)).await?;
        let (mut write, unreadable) = QueueWrite::of_readable_rows(self, &head, rules);
        write.may_move = moves;
        write.settle()?;
        let source = if head.ids_contains(blocker) {
            Some(QueueEventSource {
                node: blocker.clone(),
                version: head.node(blocker)?.uuid,
            })
        } else {
            None
        };
        let mut cause = Cause::new(QueueTrigger::Released, rules.names.current(by), source);
        write.release(blocker, &mut cause).await?;
        write.hand_over_stopped(&mut cause)?;
        let offered = write.land().await?;
        unreadable.into_iter().next().map_or(Ok(offered), Err)
    }

    /// Settles the queue after `deleted` landed, in one write: each duty
    /// on the deleted card that is not finished is ended in the queue's first
    /// finished state and kept; then everything the delete closed and every duty
    /// ended is released, as [`queue_released`](Self::queue_released) releases one
    /// node. `by` is who the event names. Answers what it did with the card's
    /// duties, and the first row on the board that could not be read.
    ///
    /// A write can only change rows on a closed node or waiting on one, so when
    /// there are none this reads the assignment rows alone and writes nothing.
    ///
    /// # Errors
    /// [`WorkError::Drift`] when rival writes outlasted the declared wait;
    /// [`WorkError::BadAssignment`] for a person's sight; storage failure.
    pub(crate) async fn queue_deleted(
        &self,
        deleted: &crate::CardDeletion,
        by: &str,
        rules: QueueRules<'_>,
    ) -> Result<DeletedDuties, WorkError> {
        let retry = WriteRetry::new(self.lock);
        loop {
            match self.queue_deleted_once(deleted, by, rules).await {
                Err(WorkError::Drift { .. }) if retry.again() => {}
                other => return other,
            }
        }
    }

    async fn queue_deleted_once(
        &self,
        deleted: &crate::CardDeletion,
        by: &str,
        rules: QueueRules<'_>,
    ) -> Result<DeletedDuties, WorkError> {
        rules.check_writes_for_agents()?;
        let closed: Vec<NodeId> = deleted
            .nodes
            .iter()
            .filter(|node| {
                matches!(
                    WorkNodeKind::of_id(node),
                    Some(WorkNodeKind::Card | WorkNodeKind::Question)
                )
            })
            .cloned()
            .collect();
        let mut touches = false;
        let mut unreadable = Vec::new();
        for row in self.assignment_rows().await? {
            match row {
                Ok(row) => {
                    touches |= closed.contains(&row.record.card)
                        || row.record.blocked_by.iter().any(|b| closed.contains(b));
                }
                Err(bad) => unreadable.push(bad),
            }
        }
        if !touches {
            return Ok(DeletedDuties {
                unreadable: unreadable.into_iter().next(),
                ..DeletedDuties::default()
            });
        }
        let head = self.queue_view(&closed).await?;
        let (mut write, unreadable) = QueueWrite::of_readable_rows(self, &head, rules);
        let mut done = DeletedDuties::default();
        let finished = rules
            .queue
            .states
            .iter()
            .find(|state| state.means == QueueStateMeans::Finished);
        if let Some(finished) = finished {
            let at = now_rfc3339().map_err(|reason| WorkError::Clock { reason })?;
            // Rows this write reads on the card, not only those the delete listed: a
            // duty set on the card while the delete landed is ended too. A row this
            // write cannot read is not among them, so it stays open.
            let on_card: Vec<NodeId> = write
                .rows
                .values()
                .filter(|node| {
                    node.assignment
                        .as_ref()
                        .is_some_and(|record| record.card == deleted.card)
                })
                .map(|node| node.id.clone())
                .collect();
            for id in &on_card {
                match write.end(id, finished, &at)? {
                    DutyEnd::Ended => done.ended.push(id.clone()),
                    DutyEnd::AlreadyFinished => done.finished.push(id.clone()),
                    DutyEnd::Unread => {}
                }
            }
        }
        write.settle()?;
        let mut cause = Cause::new(QueueTrigger::Released, rules.names.current(by), None);
        for node in closed.iter().chain(&done.ended) {
            write.release(node, &mut cause).await?;
        }
        write.hand_over_stopped(&mut cause)?;
        write.land().await?;
        done.ended.sort();
        done.finished.sort();
        done.unreadable = unreadable.into_iter().next();
        Ok(done)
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
        self.assignment_report_after_read(who, id, version, state, note, rules, limits, || {
            std::future::ready(())
        })
        .await
    }

    /// [`assignment_report`](Self::assignment_report), with `after_read` run once,
    /// after the first attempt's read and before it lands: where a rival can land
    /// unseen by that read.
    #[allow(clippy::too_many_arguments)]
    async fn assignment_report_after_read<F, Fut>(
        &self,
        who: &str,
        id: &NodeId,
        version: Uuid,
        state: &str,
        note: Option<String>,
        rules: QueueRules<'_>,
        limits: &WorkLimits,
        after_read: F,
    ) -> Result<Assignment, WorkError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let declared = rules
            .queue
            .state(state)
            .ok_or_else(|| WorkError::BadAssignment {
                reason: undeclared_state(rules.queue, state),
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
        let mut after_read = Some(after_read);
        loop {
            match self
                .assignment_report_once(
                    who,
                    id,
                    version,
                    declared,
                    note.clone(),
                    rules,
                    after_read.take(),
                )
                .await
            {
                // A rival on other work leaves this report's version standing.
                Err(WorkError::Drift { id: drifted, .. }) if drifted != *id && retry.again() => {}
                other => return other,
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn assignment_report_once<F, Fut>(
        &self,
        who: &str,
        id: &NodeId,
        version: Uuid,
        to: &QueueState,
        note: Option<String>,
        rules: QueueRules<'_>,
        after_read: Option<F>,
    ) -> Result<Assignment, WorkError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let head = self.queue_view(&[]).await?;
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
            || (!begun(rules, &record)
                && !self
                    .cards_gone_out_of_sight(&head, [&record.card], rules)
                    .await?
                    .is_empty())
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
                entered: None,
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
        let mut freed = write.follow_report(id, &current, to.means, source).await?;
        write.hand_over_stopped(&mut freed)?;
        if let Some(after_read) = after_read {
            after_read().await;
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

    /// What `by`'s move of `card` into a releasing column finishes, when the move
    /// speaks for `speaks_for`: every duty of that session on the card that is not
    /// finished, each as that session's own report of the queue's first finished
    /// state would, with what each finish frees. `None` when that session has no
    /// unfinished duty there, which costs a read of the card's own duties alone.
    /// Nothing is written: the move lands the parts in its own write.
    ///
    /// # Errors
    /// [`WorkError::BadAssignment`] when `by` is not `speaks_for` while that session
    /// has unfinished work on the card, when one of its duties there cannot finish,
    /// for a queue that declares no finished state, or for a person's sight; a row on
    /// the board that cannot be read, as a report refuses one; a malformed row or
    /// storage failure.
    pub(crate) async fn finish_on_move(
        &self,
        card: &NodeId,
        by: &str,
        speaks_for: &str,
        rules: QueueRules<'_>,
    ) -> Result<Option<MoveFinish>, WorkError> {
        let unfinished = |record: &AssignmentRecord| {
            record.card == *card
                && record
                    .assignee
                    .as_deref()
                    .is_some_and(|name| rules.same(name, speaks_for))
                && rules
                    .state_of(record)
                    .is_none_or(|state| state.means != QueueStateMeans::Finished)
        };
        let mut any = false;
        for node in self.assignment_nodes_on(card).await? {
            if let Ok(row) = crate::decode(&node).and_then(assignment_of) {
                any |= unfinished(&row.record);
            }
        }
        if !any {
            return Ok(None);
        }
        let held = rules.names.current(speaks_for).to_owned();
        if !rules.same(by, speaks_for) {
            return Err(WorkError::BadAssignment {
                reason: format!(
                    "author {by} is not this serve's name {held}, which has unfinished work on \
                     this card; move it as {held}"
                ),
            });
        }
        let finished = rules
            .queue
            .states
            .iter()
            .find(|state| state.means == QueueStateMeans::Finished)
            .ok_or_else(|| WorkError::BadAssignment {
                reason: "the board's queue declares no finished state, so no duty on this card \
                         can finish"
                    .to_owned(),
            })?;
        let head = self.queue_view(&[]).await?;
        let mut write = QueueWrite::new(self, &head, rules)?;
        // The move's own write lands no other card: the queue's write after it moves what
        // these finishes free.
        write.may_move = false;
        let rows = assignments_in(&head)?;
        let mine: Vec<&Assignment> = rows
            .values()
            .filter(|row| unfinished(&row.record))
            .collect();
        if mine.is_empty() {
            return Ok(None);
        }
        let view = View {
            head: &head,
            rules,
            rows: &rows,
            entered: None,
        };
        for row in &mine {
            may_report(&view, by, &row.record, finished)
                .map_err(|refused| cannot_finish(&view, by, row, refused))?;
        }
        let at = now_rfc3339().map_err(|reason| WorkError::Clock { reason })?;
        let author = Author::new(by)?;
        let mut sources = Vec::new();
        for row in &mine {
            let mut next = head.node(&row.id)?;
            let record = next.assignment.as_mut().ok_or_else(|| WorkError::Corrupt {
                id: row.id.clone(),
                reason: "an assignment node carries no record".to_owned(),
            })?;
            record.state = finished.name.clone();
            record.note = None;
            record.held_by = None;
            record.started_by = None;
            record.at.clone_from(&at);
            next.author = author.clone();
            next.uuid = Uuid::new_v4();
            sources.push(QueueEventSource {
                node: row.id.clone(),
                version: next.uuid,
            });
            write.place(next);
        }
        // Each finish frees under its own row's version, so each line names its own.
        let mut freed = None;
        for source in sources {
            let id = source.node.clone();
            freed = Some(
                write
                    .follow_report(&id, &held, QueueStateMeans::Finished, source)
                    .await?,
            );
        }
        if let Some(freed) = &mut freed {
            write.hand_over_stopped(freed)?;
        }
        let finished = mine.iter().map(|row| row.id.clone()).collect();
        Ok(Some(MoveFinish {
            parts: write.into_parts()?,
            finished,
        }))
    }

    /// Whether a move of `card` would have moved a card had the queue's declared column been
    /// sound, for its warning: with `frees`, a row waiting to start waits on the card or on a
    /// duty on it; with `starts`, a row waiting to start stands on a card under it, at any
    /// depth, read at `at`, one read of edges per level. A row that cannot be read is passed
    /// over. A read that fails answers `true`: the warning is said when in doubt.
    pub(crate) async fn move_would_start_work(
        &self,
        card: &NodeId,
        queue: &BoardQueue,
        (frees, starts): (bool, bool),
        at: hylla_model::Snapshot,
    ) -> bool {
        let read = async {
            let rows: Vec<Assignment> = self
                .assignment_rows()
                .await?
                .into_iter()
                .filter_map(Result::ok)
                .collect();
            let waiting: Vec<&Assignment> = rows
                .iter()
                .filter(|row| {
                    queue
                        .state(&row.record.state)
                        .is_some_and(|state| state.means == QueueStateMeans::Waiting)
                })
                .collect();
            if frees {
                let duties: Vec<&NodeId> = rows
                    .iter()
                    .filter(|row| row.record.card == *card)
                    .map(|row| &row.id)
                    .collect();
                let freed = waiting.iter().any(|row| {
                    row.record
                        .blocked_by
                        .iter()
                        .any(|blocker| blocker == card || duties.contains(&blocker))
                });
                if freed {
                    return Ok(true);
                }
            }
            if starts && !waiting.is_empty() {
                let mut seen = BTreeSet::from([card.clone()]);
                let mut level = vec![card.clone()];
                while !level.is_empty() {
                    level = self
                        .cards_under_at(&level, at)
                        .await?
                        .into_iter()
                        .map(|(child, _)| child)
                        .filter(|child| seen.insert(child.clone()))
                        .collect();
                }
                seen.remove(card);
                return Ok(waiting.iter().any(|row| seen.contains(&row.record.card)));
            }
            Ok::<_, WorkError>(false)
        };
        read.await.unwrap_or(true)
    }

    /// What `by`'s move of `card` into the queue's declared column starts under it: every
    /// free card under it, at any depth, moves into that column too, as
    /// [`QueueWrite::enter_children`] says, and every agent with work on a card so moved is
    /// handed what it does next under the `released` event; the release after the move hands
    /// over the work on `card` itself. `under` holds the cards directly under `card` at
    /// `at`, the move's own pin, as [`Self::cards_under_at`] reads them; the cards below
    /// those are read at `at` too, one read of edges per level. The rows, and the edges they
    /// are judged by, are read fresh. `None` when no card under it moves, and with no read
    /// when `under` is empty or the queue moves no card, declares a column that takes no
    /// card ([`QueueRules::moves_into_fault`], which the move's outcome warns of), or hands
    /// out nothing on a release.
    /// Nothing is written: the move lands the parts in its own write. A row that cannot be
    /// read is passed over, and the release after the move names it.
    ///
    /// # Errors
    /// [`WorkError::BadAssignment`] for a person's sight; a malformed row of what the rule
    /// reads; storage failure.
    pub(crate) async fn enter_on_move(
        &self,
        card: &NodeId,
        under: &[(NodeId, NodeId)],
        by: &str,
        at: hylla_model::Snapshot,
        rules: QueueRules<'_>,
    ) -> Result<Option<MoveEntry>, WorkError> {
        let Some(into) = rules.queue.moves_into.as_deref() else {
            return Ok(None);
        };
        if under.is_empty()
            || rules.moves_into_fault().is_some()
            || !rules.queue.triggers.contains(&QueueTrigger::Released)
        {
            return Ok(None);
        }
        rules.check_writes_for_agents()?;
        // Each card with cards under it, so the view holds the edge of every card under
        // it, with work or not.
        let mut parents = BTreeSet::new();
        let mut seen = BTreeSet::from([card.clone()]);
        let mut under = under.to_vec();
        loop {
            let mut level = Vec::new();
            for (child, parent) in under {
                parents.insert(parent);
                if seen.insert(child.clone()) {
                    level.push(child);
                }
            }
            if level.is_empty() {
                break;
            }
            under = self.cards_under_at(&level, at).await?;
        }
        parents.insert(card.clone());
        let named: Vec<NodeId> = parents.into_iter().collect();
        let head = self.queue_view(&named).await?;
        let (mut write, _) = QueueWrite::of_readable_rows(self, &head, rules);
        write.moved_outside(card, into)?;
        write.settle()?;
        let entered = write.enter_children(card)?;
        if entered.is_empty() {
            return Ok(None);
        }
        let mut cause = Cause::new(QueueTrigger::Released, rules.names.current(by), None);
        write.hand_over_moved(&mut cause)?;
        write.hand_over_stopped(&mut cause)?;
        Ok(Some(MoveEntry {
            parts: write.into_parts()?,
            entered,
        }))
    }
}

/// What a card's move into the queue's declared column starts under it, as parts the
/// move's own write lands.
pub(crate) struct MoveEntry {
    /// The moved cards' new versions and what goes with them.
    pub(crate) parts: WriteParts,
    /// The cards under it that it moves, in the order they moved.
    pub(crate) entered: Vec<NodeId>,
}

/// What a move by a duty's assignee into a releasing column finishes, as
/// parts the move's own write lands.
pub(crate) struct MoveFinish {
    /// The finished rows and what goes with them.
    pub(crate) parts: WriteParts,
    /// The duties it finishes, in id order.
    pub(crate) finished: Vec<NodeId>,
}

/// The refusal of a move that cannot finish `row`, which `who` holds, in words that
/// name the row, why, and what to do: `refused` is what [`may_report`] said.
fn cannot_finish(view: &View<'_>, who: &str, row: &Assignment, refused: WorkError) -> WorkError {
    let WorkError::BadAssignment { reason } = refused else {
        return refused;
    };
    let record = &row.record;
    let report_then = |why: &str| {
        format!("{why}. Report it with hylla_assignment_report, then move the card again.")
    };
    let why = match view.rules.state_of(record).map(|state| state.means) {
        Some(QueueStateMeans::Waiting) => {
            "it was never started. Report it started with hylla_assignment_report, then move \
             the card again."
                .to_owned()
        }
        Some(QueueStateMeans::Held) => match record.held_by.as_deref() {
            Some(holder) if view.rules.same(holder, who) => {
                "it is on hold by you. Report it started with hylla_assignment_report, then \
                 move the card again."
                    .to_owned()
            }
            holder => {
                let holder = holder.unwrap_or("someone else");
                format!(
                    "it is on hold by {holder}, and only {holder} can lift the hold. Ask \
                     {holder} to lift it, then move the card again."
                )
            }
        },
        Some(QueueStateMeans::Active) => match open_blockers(view, record) {
            Ok(Some(QueueWait::Blocked {
                by,
                out_of_sight,
                gone,
            })) => {
                let open = by.len() + out_of_sight + gone.len();
                let noun = if open == 1 { "thing" } else { "things" };
                let named = if by.is_empty() {
                    String::new()
                } else {
                    let names: Vec<&str> = by.iter().map(NodeId::as_str).collect();
                    format!(", among them {}", names.join(", "))
                };
                format!(
                    "it still waits on {open} open {noun}{named}. Move the card again once \
                     they are done."
                )
            }
            _ => report_then(&reason),
        },
        _ => report_then(&reason),
    };
    WorkError::BadAssignment {
        reason: format!("assignment {} on this card cannot finish: {why}", row.id),
    }
}

#[cfg(test)]
mod look_tests {
    use camino::Utf8PathBuf;
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
    use hylla_settings::{BoardAliases, shipped_board_queue, shipped_board_settled};

    use super::*;
    use crate::assignment::AssignmentSet;
    use crate::queue_holes::{HoleEvidence, HoleState};
    use crate::{DeclaredColumns, NewCard, NewQuestion, NewWorkNode};

    /// A real `work.db`, the shipped queue, and that queue declaring no event, so a
    /// row is written with no offer.
    struct Look {
        _dir: tempfile::TempDir,
        work: WorkGraph,
        queue: BoardQueue,
        quiet: BoardQueue,
        sight: Sight,
        names: BoardNames,
        columns: BoardColumns,
        settled: BoardSettled,
        limits: WorkLimits,
    }

    fn orch() -> Author {
        Author::new("orch").expect("author")
    }

    fn columns() -> DeclaredColumns {
        DeclaredColumns::new(["ready", "running", "backlog", "done", "vault"]).expect("columns")
    }

    impl Look {
        async fn new() -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            let mut cascade = Cascade::new();
            for definition in [STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML] {
                cascade.push(Layer::defaults(definition).expect("definition"));
            }
            let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
            let queue = shipped_board_queue().expect("the seed");
            let mut quiet = queue.clone();
            quiet.triggers.clear();
            Self {
                work: WorkGraph::open_at(&path, &cascade).await.expect("open"),
                _dir: dir,
                queue,
                quiet,
                sight: Sight::new(Reader::Agent, BTreeSet::new()),
                names: BoardNames::new(
                    BoardAliases {
                        aliases: BTreeMap::new(),
                    },
                    Vec::new(),
                ),
                columns: BoardColumns::new(
                    ["ready", "running", "backlog", "done", "vault"],
                    &BTreeSet::new(),
                ),
                settled: shipped_board_settled().expect("the seed"),
                limits: WorkLimits::resolve(&cascade).expect("limits"),
            }
        }

        fn rules(&self) -> QueueRules<'_> {
            QueueRules {
                queue: &self.queue,
                sight: &self.sight,
                names: &self.names,
                columns: &self.columns,
                settled: &self.settled,
            }
        }

        fn quiet_rules(&self) -> QueueRules<'_> {
            QueueRules {
                queue: &self.quiet,
                ..self.rules()
            }
        }

        fn state(&self, means: QueueStateMeans) -> String {
            self.queue
                .states
                .iter()
                .find(|state| state.means == means)
                .expect("declared")
                .name
                .clone()
        }

        // Box repeated fixture calls so their unoptimized callers do not reserve
        // stack space for a full write future at every await site.
        fn card(&self, key: &str, column: &str) -> impl Future<Output = WorkNode> {
            Box::pin(async move {
                self.work
                    .create_card(
                        NewCard {
                            key: key.to_owned(),
                            author: orch(),
                            title: key.to_owned(),
                            column: column.to_owned(),
                            body: "body".to_owned(),
                            to: Vec::new(),
                        },
                        &columns(),
                    )
                    .await
                    .expect("card")
            })
        }

        /// A card in the column the queue hands work out of.
        async fn ready_card(&self, key: &str) -> WorkNode {
            let column = self.queue.eligible_columns[0].clone();
            self.card(key, &column).await
        }

        /// A step of a run, which holds its column in its body.
        async fn step(&self, key: &str, column: &str) -> WorkNode {
            let run = self
                .work
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Run,
                        key: format!("run-{key}"),
                        author: orch(),
                        body: "wf".to_owned(),
                        to: Vec::new(),
                    },
                    &[],
                )
                .await
                .expect("run");
            self.work
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Card,
                        key: format!("run-{key}:{key}"),
                        author: orch(),
                        body: column.to_owned(),
                        to: Vec::new(),
                    },
                    &[(WorkEdgeKind::StepOf, run.id.clone())],
                )
                .await
                .expect("step")
        }

        fn set(
            &self,
            on: &NodeId,
            who: &str,
            state: String,
            blocked_by: Vec<NodeId>,
        ) -> AssignmentSet {
            AssignmentSet {
                card: on.clone(),
                duty: None,
                owner: Some("orch".to_owned()),
                assignee: Some(who.to_owned()),
                rank: Some(1),
                state,
                blocked_by,
                scope: "scope".to_owned(),
                author: orch(),
            }
        }

        /// A row with no offer on `on`, which `who` has heard nothing of.
        fn row(
            &self,
            on: &WorkNode,
            who: &str,
            blocked_by: Vec<NodeId>,
        ) -> impl Future<Output = Assignment> {
            Box::pin(async move {
                self.work
                    .assignment_set(
                        self.set(
                            &on.id,
                            who,
                            self.state(QueueStateMeans::Waiting),
                            blocked_by,
                        ),
                        None,
                        self.quiet_rules(),
                        &[who.to_owned()],
                        &self.limits,
                    )
                    .await
                    .expect("row")
            })
        }

        fn report(
            &self,
            who: &str,
            row: &Assignment,
            means: QueueStateMeans,
        ) -> impl Future<Output = Assignment> {
            Box::pin(async move {
                self.work
                    .assignment_report(
                        who,
                        &row.id,
                        row.version,
                        &self.state(means),
                        None,
                        self.quiet_rules(),
                        &self.limits,
                    )
                    .await
                    .expect("reported")
            })
        }

        /// What the queue has written on `on`'s thread.
        async fn lines(&self, on: &WorkNode) -> Vec<WorkNode> {
            let head = self.work.head().await.expect("head");
            head.sources_into(&on.id, WorkEdgeKind::On)
                .iter()
                .map(|id| head.node(id).expect("node"))
                .filter(|node| {
                    node.kind == WorkNodeKind::Comment
                        && node.author.as_str() == self.queue.writes_as
                        && node.change.is_none()
                })
                .collect()
        }

        async fn now(&self, on: &WorkNode) -> Assignment {
            self.work
                .assignment(&on.id, None)
                .await
                .expect("read")
                .expect("there")
        }

        /// Asks what `who` is owed on a narrow view and on a whole head, requires every
        /// fact the owed rule reads to agree between them, and answers the row owed.
        async fn owed_on_both(&self, who: &str) -> Option<NodeId> {
            let rules = self.rules();
            let (at, stored) = self.work.pinned_assignment_nodes().await.expect("rows");
            let rows: Vec<Assignment> = stored
                .iter()
                .map(|node| crate::decode(node).and_then(assignment_of).expect("row"))
                .collect();
            let narrow = self
                .work
                .narrow_view(who, rules, stored, &rows, at)
                .await
                .expect("narrow");
            let head = self.work.head().await.expect("head");
            let (in_narrow, in_head) = (
                assignments_in(&narrow).expect("rows"),
                assignments_in(&head).expect("rows"),
            );
            let (narrow_view, head_view) = (
                View {
                    head: &narrow,
                    rules,
                    rows: &in_narrow,
                    entered: None,
                },
                View {
                    head: &head,
                    rules,
                    rows: &in_head,
                    entered: None,
                },
            );
            for row in rows
                .iter()
                .filter(|row| row.record.assignee.as_deref() == Some(who))
            {
                assert_eq!(
                    narrow.column_of(&row.record.card).expect("narrow"),
                    head.column_of(&row.record.card).expect("head"),
                    "{who}: its card's column"
                );
                for blocker in &row.record.blocked_by {
                    assert_eq!(
                        released(&narrow_view, blocker).expect("narrow"),
                        released(&head_view, blocker).expect("head"),
                        "{who}: {blocker}"
                    );
                    if WorkNodeKind::of_id(blocker) == Some(WorkNodeKind::Question) {
                        assert_eq!(
                            narrow.sources_into(blocker, WorkEdgeKind::Answers),
                            head.sources_into(blocker, WorkEdgeKind::Answers),
                            "{who}: {blocker}"
                        );
                    }
                }
            }
            let owed = |view: &WorkHead| {
                let (write, _) = QueueWrite::of_readable_rows(&self.work, view, rules);
                write.owed(who).expect("owed").map(|row| row.id)
            };
            let (by_narrow, by_head) = (owed(&narrow), owed(&head));
            assert_eq!(by_narrow, by_head, "{who}: the two views answer alike");
            by_head
        }
    }

    /// The narrow view answers as a whole head does, for each way a blocker finishes,
    /// and while each of them has not.
    #[tokio::test]
    async fn a_narrow_view_answers_as_a_head_does_for_every_blocker() {
        let l = Look::new().await;

        let gate = l.card("gate", "backlog").await;
        let on_card = l.ready_card("on-card").await;
        let row = l.row(&on_card, "r1", vec![gate.id.clone()]).await;
        assert_eq!(
            l.owed_on_both("r1").await,
            None,
            "control: the card is open"
        );
        l.work
            .move_card(&gate, orch(), "done", &columns())
            .await
            .expect("moved");
        assert_eq!(l.owed_on_both("r1").await, Some(row.id), "the card");

        let asked_on = l.card("asked-on", "backlog").await;
        let question = l
            .work
            .ask(
                &asked_on.id,
                NewQuestion {
                    key: "which".to_owned(),
                    author: orch(),
                    title: "Which?".to_owned(),
                    body: "which?".to_owned(),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: None,
                },
                &l.limits,
                &[],
            )
            .await
            .expect("asked");
        let on_question = l.ready_card("on-question").await;
        let row = l.row(&on_question, "r2", vec![question.id.clone()]).await;
        assert_eq!(l.owed_on_both("r2").await, None, "control: not answered");
        l.work
            .answer(&question, orch(), "this")
            .await
            .expect("answered");
        assert_eq!(l.owed_on_both("r2").await, Some(row.id), "the question");

        let first = l.ready_card("first").await;
        let blocker = l.row(&first, "r3", Vec::new()).await;
        let on_duty = l.ready_card("on-duty").await;
        let row = l.row(&on_duty, "r4", vec![blocker.id.clone()]).await;
        assert_eq!(l.owed_on_both("r4").await, None, "control: not finished");
        let started = l.report("r3", &blocker, QueueStateMeans::Active).await;
        l.report("r3", &started, QueueStateMeans::Finished).await;
        assert_eq!(l.owed_on_both("r4").await, Some(row.id), "the assignment");

        let unfinished_on = l.ready_card("unfinished-on").await;
        let unfinished = l.row(&unfinished_on, "r7", Vec::new()).await;
        let on_its_card = l.ready_card("on-its-card").await;
        let row = l.row(&on_its_card, "r8", vec![unfinished.id.clone()]).await;
        assert_eq!(
            l.owed_on_both("r8").await,
            None,
            "control: its card is open"
        );
        l.work
            .move_card(&unfinished_on, orch(), "done", &columns())
            .await
            .expect("moved");
        assert_eq!(l.owed_on_both("r8").await, Some(row.id), "the duty's card");

        let open_step = l.step("open-step", "backlog").await;
        let on_open_step = l.ready_card("on-open-step").await;
        l.row(&on_open_step, "r5", vec![open_step.id.clone()]).await;
        assert_eq!(
            l.owed_on_both("r5").await,
            None,
            "control: its step is open"
        );
        let done_step = l.step("done-step", "done").await;
        let on_done_step = l.ready_card("on-done-step").await;
        let row = l.row(&on_done_step, "r6", vec![done_step.id.clone()]).await;
        assert_eq!(l.owed_on_both("r6").await, Some(row.id), "the step");
    }

    /// Asks a question on `on`, unanswered.
    async fn question(l: &Look, on: &WorkNode, key: &str) -> WorkNode {
        l.work
            .ask(
                &on.id,
                NewQuestion {
                    key: key.to_owned(),
                    author: orch(),
                    title: "Which?".to_owned(),
                    body: "which?".to_owned(),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: None,
                },
                &l.limits,
                &[],
            )
            .await
            .expect("asked")
    }

    /// Every fact a queue rule reads answers alike on the narrow view and a whole head:
    /// each blocker's sight and finish, what each session does next and is owed, and
    /// what a settle stops. A question on a private card is seen only through a card no
    /// row names, so this fails on a view that leaves that card out. A session asked for
    /// by an older name, and a row a newer line passed over, each have an answer of their
    /// own that the two views must both reach, not only agree on. The cards with work under
    /// each card, which a ticket's move judges, read alike too.
    /// Red: in `WorkGraph::narrow_head_with`, right after the first `edges_by_ids_at`, add
    /// `outgoing.retain(|edge| edge.relation_kind.as_deref() != Some("child_of"));`.
    #[allow(clippy::too_many_lines)]
    #[tokio::test]
    async fn a_queue_view_reads_as_a_head_does_for_every_fact_a_rule_reads() {
        let l = Look::new().await;
        let sight = Sight::new(Reader::Agent, BTreeSet::from(["vault".to_owned()]));
        let names = BoardNames::new(
            BoardAliases {
                aliases: BTreeMap::from([("old-r10".to_owned(), "r10".to_owned())]),
            },
            Vec::new(),
        );
        let rules = QueueRules {
            sight: &sight,
            names: &names,
            ..l.rules()
        };
        let vault = l.card("vault-card", "vault").await;
        let public = l.card("public-card", "backlog").await;
        l.card("unrelated-card", "backlog").await;

        let private_question = question(&l, &vault, "private-which").await;
        let open_question = question(&l, &public, "open-which").await;
        let answered = question(&l, &public, "answered-which").await;
        l.work
            .answer(&answered, orch(), "this")
            .await
            .expect("answered");
        let vault_duty = l.card("vault-duty", "vault").await;
        let vault_row = l.row(&vault_duty, "r0", Vec::new()).await;
        let open_step = l.step("open-step", "backlog").await;
        let done_step = l.step("done-step", "done").await;
        for (who, key, blocker) in [
            ("r1", "on-private-card", vault.id.clone()),
            ("r2", "on-private-question", private_question.id.clone()),
            ("r3", "on-open-question", open_question.id.clone()),
            ("r4", "on-answered", answered.id.clone()),
            ("r5", "on-private-duty", vault_row.id.clone()),
            ("r6", "on-open-step", open_step.id.clone()),
            ("r7", "on-done-step", done_step.id.clone()),
        ] {
            let on = l.ready_card(key).await;
            l.row(&on, who, vec![blocker]).await;
        }

        // Deleted from a column this sight may not see, so nothing of it is read back,
        // though only the card's history says where it stood.
        let gone_from_vault = l.card("gone-from-vault", "vault").await;
        l.row(&gone_from_vault, "r12", Vec::new()).await;
        l.work.delete_card(&gone_from_vault).await.expect("deleted");

        let aliased = l.ready_card("under-a-new-name").await;
        let aliased_row = l.row(&aliased, "r10", Vec::new()).await;
        // Told of the lesser row, then of the better, which finishes under a queue that
        // says nothing: the lesser row's line is older than the last that session heard.
        let lesser = l.ready_card("told-lesser").await;
        let lesser_row = l
            .work
            .assignment_set(
                AssignmentSet {
                    rank: Some(5),
                    ..l.set(
                        &lesser.id,
                        "r11",
                        l.state(QueueStateMeans::Waiting),
                        Vec::new(),
                    )
                },
                None,
                l.rules(),
                &["r11".to_owned()],
                &l.limits,
            )
            .await
            .expect("told first");
        assert!(lesser_row.record.offer.is_some(), "{lesser_row:?}");
        let better = l.ready_card("told-better").await;
        let better_row = l
            .work
            .assignment_set(
                l.set(
                    &better.id,
                    "r11",
                    l.state(QueueStateMeans::Waiting),
                    Vec::new(),
                ),
                None,
                l.rules(),
                &["r11".to_owned()],
                &l.limits,
            )
            .await
            .expect("told next");
        let started = l.report("r11", &better_row, QueueStateMeans::Active).await;
        l.report("r11", &started, QueueStateMeans::Finished).await;

        // A ticket with no row: one card under it with work, one without.
        let ticket = l.card("ticket", "backlog").await;
        let mut under = Vec::new();
        for key in ["under-with-work", "under-bare"] {
            under.push(
                l.work
                    .create_card_referencing(
                        NewCard {
                            key: key.to_owned(),
                            author: orch(),
                            title: key.to_owned(),
                            column: "backlog".to_owned(),
                            body: "body".to_owned(),
                            to: Vec::new(),
                        },
                        &columns(),
                        &l.limits,
                        Vec::new(),
                        &[],
                        Some(&ticket.id),
                    )
                    .await
                    .expect("card"),
            );
        }
        l.row(&under[0], "r13", Vec::new()).await;

        // Each told, then one card moved away and one deleted with no release, so a
        // settle stops both. Last, since any queue write settles them itself.
        let told_card = l.ready_card("told-then-moved").await;
        l.row(&told_card, "r8", Vec::new()).await;
        let gone_card = l.ready_card("told-then-deleted").await;
        l.row(&gone_card, "r9", Vec::new()).await;
        for who in ["r8", "r9"] {
            l.work
                .queue_owed_check(who, l.rules())
                .await
                .expect("look")
                .expect("told");
        }
        l.work
            .move_card(&told_card, orch(), "backlog", &columns())
            .await
            .expect("moved");
        let gone_now = l.work.node(&gone_card.id).await.expect("card");
        l.work.delete_card(&gone_now).await.expect("deleted");

        let view = l.work.queue_view(&[]).await.expect("view");
        let head = l.work.head().await.expect("head");
        assert_eq!(view.at(), head.at(), "control: no write since");
        assert!(
            view.row_count() < head.row_count(),
            "control: the view left rows out"
        );
        let (on_view, on_head) = (
            assignments_in(&view).expect("rows"),
            assignments_in(&head).expect("rows"),
        );
        assert_eq!(on_view, on_head);
        let (over_view, over_head) = (
            View {
                head: &view,
                rules,
                rows: &on_view,
                entered: None,
            },
            View {
                head: &head,
                rules,
                rows: &on_head,
                entered: None,
            },
        );
        assert!(
            !sees_blocker(&sight, &head, &private_question.id).expect("head"),
            "control: this question is hidden"
        );
        assert!(
            sees_blocker(&sight, &head, &open_question.id).expect("head"),
            "control: this one is not"
        );
        for row in on_head.values() {
            assert_eq!(
                view.column_of(&row.record.card).ok(),
                head.column_of(&row.record.card).ok(),
                "{}",
                row.id
            );
            for blocker in &row.record.blocked_by {
                assert_eq!(
                    sees_blocker(&sight, &view, blocker).expect("view"),
                    sees_blocker(&sight, &head, blocker).expect("head"),
                    "{blocker}"
                );
                assert_eq!(
                    released(&over_view, blocker).expect("view"),
                    released(&over_head, blocker).expect("head"),
                    "{blocker}"
                );
            }
        }
        // The cards with work under each card, which a ticket's move judges.
        let row_cards: BTreeSet<NodeId> = on_head
            .values()
            .map(|row| row.record.card.clone())
            .collect();
        let with_work = |over: &WorkHead, card: &NodeId| -> Vec<NodeId> {
            over.sources_into(card, WorkEdgeKind::ChildOf)
                .into_iter()
                .filter(|child| row_cards.contains(child))
                .collect()
        };
        assert_eq!(
            with_work(&head, &ticket.id),
            vec![under[0].id.clone()],
            "control: a card with work is under the ticket"
        );
        for card in head.ids_of(WorkNodeKind::Card) {
            assert_eq!(with_work(&view, &card), with_work(&head, &card), "{card}");
        }
        let settled = |over: &WorkHead| {
            let (mut write, _) = QueueWrite::of_readable_rows(&l.work, over, rules);
            write.settle().expect("settle");
            let halted: Vec<(String, NodeId, NodeId, String)> = write
                .halted
                .iter()
                .map(|h| {
                    (
                        h.session.clone(),
                        h.card.clone(),
                        h.row.clone(),
                        h.why.clone(),
                    )
                })
                .collect();
            (write.touched.clone(), write.stopped.clone(), halted)
        };
        let on_both = settled(&view);
        assert_eq!(on_both, settled(&head));
        assert!(
            on_both.0.len() >= 2,
            "control: a settle stopped the moved and the deleted: {:?}",
            on_both.0
        );
        assert!(
            matches!(
                next_among(&over_view, "old-r10", BadCard::Fails).expect("view"),
                NextWork::Next(row) if row.id == aliased_row.id
            ),
            "an older name means its session"
        );
        for (over, rows) in [(&view, &on_view), (&head, &on_head)] {
            let on_it = View {
                head: over,
                rules,
                rows,
                entered: None,
            };
            assert_eq!(
                l.work
                    .cards_gone_out_of_sight(
                        over,
                        [&gone_from_vault.id, &gone_card.id, &aliased.id],
                        rules
                    )
                    .await
                    .expect("read"),
                BTreeSet::from([gone_from_vault.id.clone()]),
                "only the card gone from out of sight, and control: not one gone in it"
            );
            let raw = next_among(&on_it, "r12", BadCard::Fails).expect("next");
            assert!(
                matches!(&raw, NextWork::Waiting(rows) if rows.len() == 1),
                "control: the rule alone holds it: {raw:?}"
            );
            let left = l
                .work
                .without_rows_gone_from_sight(raw, over, rules)
                .await
                .expect("read");
            assert!(
                matches!(&left, NextWork::Waiting(rows) if rows.is_empty()),
                "{left:?}"
            );
        }
        for who in [
            "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "old-r10", "r11",
            "r12", "no-one",
        ] {
            assert_eq!(
                next_among(&over_view, who, BadCard::Fails).expect("view"),
                next_among(&over_head, who, BadCard::Fails).expect("head"),
                "{who}"
            );
            let owed = |over: &WorkHead| {
                let (write, _) = QueueWrite::of_readable_rows(&l.work, over, rules);
                write.owed(who).expect("owed").map(|row| row.id)
            };
            let on_head = owed(&head);
            assert_eq!(owed(&view), on_head, "{who}");
            let (at, stored) = l.work.pinned_assignment_nodes().await.expect("rows");
            let rows: Vec<Assignment> = stored
                .iter()
                .map(|node| crate::decode(node).and_then(assignment_of).expect("row"))
                .collect();
            let narrow = l
                .work
                .narrow_view(who, rules, stored, &rows, at)
                .await
                .expect("narrow");
            assert_eq!(owed(&narrow), on_head, "{who}: the view a look reads");
            if who == "r11" {
                assert_eq!(on_head, Some(lesser_row.id.clone()), "told again");
            }
        }

        let lone_card = l.card("lone-card", "vault").await;
        let lone = question(&l, &lone_card, "lone-which").await;
        let named = l
            .work
            .queue_view(std::slice::from_ref(&lone.id))
            .await
            .expect("view");
        assert!(named.ids_contains(&lone.id), "a named row is read");
        assert!(
            !sees_blocker(&sight, &named, &lone.id).expect("view"),
            "a named question goes by its own card"
        );
    }

    /// The rows alone answer no only for work the owed rule itself passes over, and yes
    /// for each kind it could pick. A look a no stops pays for nothing more, so a wrong no
    /// would lose that session's line for good. Each row belongs to its own session, so
    /// no other row can change that session's answer.
    #[allow(clippy::too_many_lines)]
    #[tokio::test]
    async fn the_rows_alone_never_say_no_to_what_is_owed() {
        let l = Look::new().await;
        let names = BoardNames::new(
            BoardAliases {
                aliases: BTreeMap::from([("old-r1".to_owned(), "r1".to_owned())]),
            },
            Vec::new(),
        );
        let rules = QueueRules {
            names: &names,
            ..l.rules()
        };

        let fresh = l.ready_card("fresh").await;
        l.row(&fresh, "r1", Vec::new()).await;

        let no_rank = l.ready_card("no-rank").await;
        l.work
            .assignment_set(
                AssignmentSet {
                    rank: None,
                    ..l.set(
                        &no_rank.id,
                        "r2",
                        l.state(QueueStateMeans::Waiting),
                        Vec::new(),
                    )
                },
                None,
                l.quiet_rules(),
                &["r2".to_owned()],
                &l.limits,
            )
            .await
            .expect("no rank");

        let told = l.ready_card("told").await;
        l.row(&told, "r3", Vec::new()).await;
        l.work
            .queue_owed_check("r3", l.rules())
            .await
            .expect("look")
            .expect("told");

        let began = l.ready_card("began").await;
        let row = l.row(&began, "r4", Vec::new()).await;
        l.report("r4", &row, QueueStateMeans::Active).await;

        let held = l.ready_card("held").await;
        l.work
            .assignment_set(
                l.set(&held.id, "r5", l.state(QueueStateMeans::Held), Vec::new()),
                None,
                l.quiet_rules(),
                &["r5".to_owned()],
                &l.limits,
            )
            .await
            .expect("held");

        let finished = l.ready_card("finished").await;
        let row = l.row(&finished, "r6", Vec::new()).await;
        let row = l.report("r6", &row, QueueStateMeans::Active).await;
        l.report("r6", &row, QueueStateMeans::Finished).await;

        let parked = l.card("parked", "backlog").await;
        l.row(&parked, "r7", Vec::new()).await;

        let handed_running = l.ready_card("handed-running").await;
        l.work
            .assignment_set(
                l.set(
                    &handed_running.id,
                    "r8",
                    l.state(QueueStateMeans::Active),
                    Vec::new(),
                ),
                None,
                l.quiet_rules(),
                &["r8".to_owned()],
                &l.limits,
            )
            .await
            .expect("running");

        let lesser = l.ready_card("lesser").await;
        let told_lesser = AssignmentSet {
            rank: Some(5),
            ..l.set(
                &lesser.id,
                "r9",
                l.state(QueueStateMeans::Waiting),
                Vec::new(),
            )
        };
        l.work
            .assignment_set(told_lesser, None, l.rules(), &["r9".to_owned()], &l.limits)
            .await
            .expect("told first");
        let better = l.ready_card("better").await;
        let row = l
            .work
            .assignment_set(
                l.set(
                    &better.id,
                    "r9",
                    l.state(QueueStateMeans::Waiting),
                    Vec::new(),
                ),
                None,
                l.rules(),
                &["r9".to_owned()],
                &l.limits,
            )
            .await
            .expect("told next");
        let row = l.report("r9", &row, QueueStateMeans::Active).await;
        l.report("r9", &row, QueueStateMeans::Finished).await;

        let head = l.work.head().await.expect("head");
        let rows: Vec<Assignment> = assignments_in(&head).expect("rows").into_values().collect();
        let (write, _) = QueueWrite::of_readable_rows(&l.work, &head, rules);
        for (who, could, owed) in [
            ("old-r1", true, true),
            ("r2", false, false),
            ("r3", false, false),
            ("r4", false, false),
            ("r5", false, false),
            ("r6", false, false),
            ("r7", true, false),
            ("r8", true, true),
            ("r9", true, true),
            ("no-one", false, false),
        ] {
            assert_eq!(could_be_owed(rules, who, &rows), could, "{who}: the rows");
            assert_eq!(
                write.owed(who).expect("owed").is_some(),
                owed,
                "{who}: the rule"
            );
        }
    }

    /// A rival landing across the read of the rows leaves them newer than the mark, so
    /// the read takes the rows at the mark. A row changed since reads as it stood, and
    /// one written since is not there.
    #[tokio::test]
    async fn rows_read_across_a_rival_write_read_as_they_stood_at_the_mark() {
        let l = Look::new().await;
        let on = l.ready_card("rewritten").await;
        let row = l.row(&on, "r1", Vec::new()).await;
        let (quiet_at, quiet_rows) = l
            .work
            .pinned_assignment_nodes()
            .await
            .expect("control: no rival");
        assert_eq!(quiet_rows.len(), 1);
        assert_eq!(quiet_at, l.work.high_water().await.expect("mark"));

        let later = l.ready_card("later").await;
        let (at, rows) = l
            .work
            .pinned_assignment_nodes_after_mark(|| async {
                l.work
                    .assignment_set(
                        l.set(&on.id, "r1", l.state(QueueStateMeans::Held), Vec::new()),
                        Some(row.version),
                        l.quiet_rules(),
                        &[],
                        &l.limits,
                    )
                    .await
                    .expect("held");
                l.row(&later, "r2", Vec::new()).await;
            })
            .await
            .expect("rows");
        assert!(
            at < l.work.high_water().await.expect("mark"),
            "a rival landed"
        );
        let read: Vec<Assignment> = rows
            .iter()
            .map(|node| crate::decode(node).and_then(assignment_of).expect("row"))
            .collect();
        assert_eq!(read.len(), 1, "a row written since is not there: {read:?}");
        assert_eq!(read[0].version, row.version, "the row as it stood");
    }

    /// A hold landing after a look read the row leaves the look's write refused, and
    /// the look reads again, finds the hold and sends nothing. The hold bumped the row
    /// the look was writing, so this is the retry and nothing else.
    #[tokio::test]
    async fn a_look_reads_again_over_a_hold_that_landed_after_its_read() {
        let l = Look::new().await;
        let on = l.ready_card("work").await;
        let row = l.row(&on, "r1", Vec::new()).await;

        let handed = l
            .work
            .queue_owed_check_after_read("r1", l.rules(), || async {
                l.work
                    .assignment_set(
                        l.set(&on.id, "r1", l.state(QueueStateMeans::Held), Vec::new()),
                        Some(row.version),
                        l.quiet_rules(),
                        &[],
                        &l.limits,
                    )
                    .await
                    .expect("held");
            })
            .await
            .expect("the look goes on past a rival");
        assert_eq!(handed, None);
        let held = l.now(&on).await;
        assert_eq!(held.record.state, l.state(QueueStateMeans::Held));
        assert_eq!(held.record.offer, None);
        assert!(l.lines(&on).await.is_empty());
    }

    /// The limit of a look: its write can anchor only the row it revises, so a card
    /// moving away after its read still gets the offer and the line. The next write that
    /// touches the row spends the offer. A card moved back first keeps it: no second
    /// line, and the holes report is what still says the row was never started.
    #[tokio::test]
    async fn a_card_moving_away_after_a_looks_read_keeps_a_stale_offer() {
        let l = Look::new().await;
        let move_to = async |card: &WorkNode, column: &str| {
            let moved = l
                .work
                .move_card(card, orch(), column, &columns())
                .await
                .expect("moved");
            l.work
                .queue_released(&moved.id, "orch", l.rules())
                .await
                .expect("settled");
            moved
        };

        let on = l.ready_card("stays-stale").await;
        let row = l.row(&on, "r1", Vec::new()).await;
        let handed = l
            .work
            .queue_owed_check_after_read("r1", l.rules(), || async {
                move_to(&on, "backlog").await;
            })
            .await
            .expect("look")
            .expect("nothing anchors the write on the card");
        assert_eq!(handed.id, row.id);
        let moved = l.work.node(&on.id).await.expect("card");
        assert_eq!(moved.column.as_deref(), Some("backlog"));
        let said = l.lines(&on).await;
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].body.starts_with("Next work"), "{}", said[0].body);
        let next = l.work.queue_next("r1", l.rules()).await.expect("next");
        assert!(
            matches!(&next, NextWork::Waiting(rows)
                if matches!(rows[0].1, QueueWait::NotEligible { .. })),
            "the read stays the truth: {next:?}"
        );

        move_to(&moved, "ready").await;
        assert_eq!(l.lines(&on).await.len(), 1, "no one tells it again");
        let again = l
            .work
            .queue_owed_check("r1", l.rules())
            .await
            .expect("look");
        assert_eq!(again, None, "a look cannot repair it");
        let quiet = time::Duration::seconds(i64::from(l.queue.quiet_seconds) + 1);
        let holes = l
            .work
            .board_holes(
                Some(l.rules()),
                &orch(),
                || time::OffsetDateTime::now_utc() + quiet,
                |_, _, _| Ok(HoleEvidence::default()),
            )
            .await
            .expect("holes");
        assert!(
            holes
                .rows
                .iter()
                .any(|hole| hole.state == HoleState::NotStarted
                    && hole.assignment_id.as_ref() == Some(&row.id)),
            "{holes:?}"
        );

        let on = l.ready_card("spent").await;
        l.row(&on, "r2", Vec::new()).await;
        l.work
            .queue_owed_check_after_read("r2", l.rules(), || async {
                move_to(&on, "backlog").await;
            })
            .await
            .expect("look")
            .expect("told");
        let moved = l.work.node(&on.id).await.expect("card");
        l.work
            .queue_released(&moved.id, "orch", l.rules())
            .await
            .expect("settled");
        assert_eq!(l.now(&on).await.record.offer, None, "a write spent it");
        move_to(&moved, "ready").await;
        assert_eq!(l.lines(&on).await.len(), 2, "so what frees it tells again");
    }

    /// A row for `who` at `rank` with no offer, so the ranks say which comes next.
    async fn ranked(l: &Look, on: &WorkNode, who: &str, rank: u32) -> Assignment {
        l.work
            .assignment_set(
                AssignmentSet {
                    rank: Some(rank),
                    ..l.set(&on.id, who, l.state(QueueStateMeans::Waiting), Vec::new())
                },
                None,
                l.quiet_rules(),
                &[who.to_owned()],
                &l.limits,
            )
            .await
            .expect("row")
    }

    /// `who` reports `row` as `means` under the shipped queue.
    async fn said(
        l: &Look,
        who: &str,
        row: &Assignment,
        means: QueueStateMeans,
    ) -> Result<Assignment, WorkError> {
        l.work
            .assignment_report(
                who,
                &row.id,
                row.version,
                &l.state(means),
                None,
                l.rules(),
                &l.limits,
            )
            .await
    }

    /// A rival's write on the next row, landing after a finish report read the board
    /// and before it lands, is no refusal of the report: the report's own version still
    /// stands, so the report is built again over the rival's row and lands, and the
    /// rival's write stands under it.
    #[tokio::test]
    async fn a_rival_on_the_next_row_after_a_reports_read_has_it_built_again() {
        let l = Look::new().await;
        let doing = l.ready_card("doing").await;
        let after = l.ready_card("after").await;
        let row = ranked(&l, &doing, "r1", 1).await;
        let next_row = ranked(&l, &after, "r1", 2).await;
        let started = said(&l, "r1", &row, QueueStateMeans::Active)
            .await
            .expect("started");
        let rival = std::cell::Cell::new(None);

        let done = l
            .work
            .assignment_report_after_read(
                "r1",
                &started.id,
                started.version,
                &l.state(QueueStateMeans::Finished),
                None,
                l.rules(),
                &l.limits,
                || async {
                    let edited = l
                        .work
                        .assignment_set(
                            AssignmentSet {
                                rank: Some(2),
                                scope: "the rival's scope".to_owned(),
                                ..l.set(
                                    &after.id,
                                    "r1",
                                    l.state(QueueStateMeans::Waiting),
                                    Vec::new(),
                                )
                            },
                            Some(next_row.version),
                            l.rules(),
                            &["r1".to_owned()],
                            &l.limits,
                        )
                        .await;
                    rival.set(Some(edited));
                },
            )
            .await
            .expect("the report stands over a rival on the next row");
        let edited = rival
            .into_inner()
            .expect("the rival ran between the report's read and its landing")
            .expect("the rival landed first, over the row the report had read");
        assert_eq!(
            edited.record.offer, None,
            "control: running work, so the rival handed nothing over"
        );
        assert_eq!(done.record.state, l.state(QueueStateMeans::Finished));
        assert_eq!(l.now(&doing).await.version, done.version);
        let next = l.now(&after).await;
        assert_ne!(
            next.version, edited.version,
            "the report was built again and wrote over the rival's row"
        );
        assert_eq!(next.scope, "the rival's scope", "the rival's write stands");
        assert_eq!(
            next.record.offer.as_ref().map(|offer| offer.generation),
            Some(next.version),
            "the rebuilt report handed it over"
        );
        assert_eq!(l.lines(&after).await.len(), 1);
    }

    /// Two handovers from one read land once: a rival handing the row over after this
    /// handover read the board leaves this one's write refused as drift, whole, with no
    /// second line, and the rival's offer stands.
    #[tokio::test]
    async fn a_handover_after_a_rival_landed_on_its_read_is_refused_whole() {
        let l = Look::new().await;
        let on = l.ready_card("raced").await;
        l.row(&on, "r1", Vec::new()).await;
        let rival = std::cell::Cell::new(None);

        let lost = l
            .work
            .queue_available_after_read("r1", l.rules(), || async {
                rival.set(Some(l.work.queue_available("r1", l.rules()).await));
            })
            .await;
        let won = match rival
            .into_inner()
            .expect("the rival ran between the read and the landing")
        {
            Ok(NextWork::Next(row)) => row,
            other => panic!("the rival hands it over: {other:?}"),
        };
        assert!(matches!(lost, Err(WorkError::Drift { .. })), "{lost:?}");
        assert_eq!(l.lines(&on).await.len(), 1);
        let stands = l.now(&on).await;
        assert_eq!(stands.version, won.version);
        assert_eq!(
            stands.record.offer.expect("offered").generation,
            stands.version
        );
    }

    /// Two reports of a start from one version land once: a rival's start landing
    /// after this report read the row leaves this one told the row moved, naming the
    /// version there.
    #[tokio::test]
    async fn a_start_after_a_rival_started_on_its_read_is_told_the_row_moved() {
        let l = Look::new().await;
        let on = l.ready_card("raced").await;
        let row = l.row(&on, "r1", Vec::new()).await;
        let rival = std::cell::Cell::new(None);

        let lost = l
            .work
            .assignment_report_after_read(
                "r1",
                &row.id,
                row.version,
                &l.state(QueueStateMeans::Active),
                None,
                l.rules(),
                &l.limits,
                || async {
                    rival.set(Some(said(&l, "r1", &row, QueueStateMeans::Active).await));
                },
            )
            .await;
        let won = rival
            .into_inner()
            .expect("the rival ran between the read and the landing")
            .expect("the rival's start lands");
        match lost {
            Err(WorkError::AssignmentDrift { current }) => {
                assert_eq!(current, Some(won.version.to_string()), "says what is there");
            }
            other => panic!("exactly one lands: {other:?}"),
        }
        assert_eq!(l.now(&on).await.version, won.version);
    }

    /// Only a row that cannot be read is passed over. Any other error still
    /// fails the call, and [`BadCard::Fails`] fails on both.
    #[test]
    fn only_a_row_that_cannot_be_read_is_passed_over() {
        let unreadable = || {
            Err::<(), _>(WorkError::Corrupt {
                id: hylla_model::NodeIdBuilder::new(
                    &hylla_model::ArtifactRef::new("hylla.work", "main").expect("artifact"),
                )
                .segment(WorkNodeKind::Card.segment())
                .segment("unreadable")
                .build(),
                reason: "not a work row".to_owned(),
            })
        };
        let refused = || {
            Err::<(), _>(WorkError::Storage(
                hylla_storage::StorageError::NodeIdentityReadUnsupported,
            ))
        };
        assert!(matches!(BadCard::PassedOver.judge(unreadable()), Ok(None)));
        assert!(matches!(
            BadCard::PassedOver.judge(refused()),
            Err(WorkError::Storage(
                hylla_storage::StorageError::NodeIdentityReadUnsupported
            ))
        ));
        assert!(BadCard::Fails.judge(unreadable()).is_err());
        assert!(BadCard::Fails.judge(refused()).is_err());
    }

    /// The version of `running`'s own node, which a write moving a card into it lands with.
    async fn running_node(l: &Look) -> Option<Uuid> {
        l.work
            .read_column_guard("running")
            .await
            .expect("the column's node")
            .read
            .map(|(node, _)| node.uuid)
    }

    /// A write that moves no card lands with no column's node, so a card entering that
    /// column meanwhile cannot refuse it: a finish that frees a row on a card in Running
    /// leaves Running's node as it was.
    /// Red: in `QueueWrite::target_guard`, take the column from `self.target()` in place of the
    /// first entry of `self.moves`.
    #[tokio::test]
    async fn a_write_that_moves_no_card_lands_with_no_column_node() {
        let l = Look::new().await;
        let a = l.ready_card("a").await;
        let b = l.card("b", "running").await;
        let duty = l.row(&a, "a1", Vec::new()).await;
        l.row(&b, "b1", vec![duty.id.clone()]).await;
        let started = l.report("a1", &duty, QueueStateMeans::Active).await;
        let before = running_node(&l).await;

        l.report("a1", &started, QueueStateMeans::Finished).await;
        assert_eq!(running_node(&l).await, before);
        assert_eq!(
            l.work.node(&b.id).await.expect("the card").uuid,
            b.uuid,
            "control: the card did not move"
        );
    }
}
