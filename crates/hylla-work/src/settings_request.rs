//! A settings change an agent asks for is a question on the board, and the
//! person's Approve or Deny is its answer.
//!
//! The question carries every row the change would write and the same as a
//! person reads it, so the record of what was asked stays on the board with
//! who asked and who decided. The decision is made only here: `settings.db`
//! records it, applying an approval in the same transaction, and only then is
//! the answer written, carrying the decision and, for a denial, the person's
//! words back to the agent that asked.

use std::collections::{BTreeMap, BTreeSet};

use hylla_model::NodeId;
use hylla_settings::{
    DecidedRequest, SettingsChangeSet, SettingsDb, SettingsDecision, SettingsError, ShownChange,
};
use serde::{Deserialize, Serialize};

use crate::{
    Author, BoardOrder, NewQuestion, WorkEdgeKind, WorkError, WorkGraph, WorkHead, WorkLimits,
    WorkNode, WorkNodeKind,
};

/// One tool call an agent made that would change settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsCall {
    /// The tool's wire name.
    pub tool: String,
    /// Its arguments, as the agent sent them.
    pub arguments: serde_json::Value,
}

/// What a question asks, or what its answer decided.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum SettingsApproval {
    /// On a question: the change an agent asks the person to approve.
    Request {
        /// Why, in the agent's words, which the person reads first.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        /// The calls the agent made, in order.
        calls: Vec<SettingsCall>,
        /// Every row they change, which an approval applies.
        changes: SettingsChangeSet,
        /// The same, as a person reads it.
        shown: Vec<ShownChange>,
    },
    /// On an answer: the person's decision.
    Decision {
        /// `true` for approved.
        approved: bool,
        /// What the person said; on a denial it tells the agent what they
        /// want instead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        comment: Option<String>,
        /// How many rows the approval wrote; 0 for a denial.
        changed: usize,
    },
}

/// What an agent asks to change, as one request.
#[derive(Debug, Clone)]
pub struct AskedChange {
    /// Why, in the agent's words.
    pub reason: Option<String>,
    /// The calls the agent made, in order.
    pub calls: Vec<SettingsCall>,
    /// Every row they change.
    pub changes: SettingsChangeSet,
}

/// A decision the person made and the answer that records it.
#[derive(Debug, Clone)]
pub struct Decided {
    /// The answer on the board.
    pub answer: WorkNode,
    /// What `settings.db` recorded.
    pub decision: DecidedRequest,
    /// Why what the decision released was not pushed to the agents it held.
    /// The decision stands, and each of them is handed its work by its next
    /// event.
    pub queue_push_failed: Option<String>,
}

/// What a catch-up pass over recorded decisions did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FinishedDecisions {
    /// The questions it answered.
    pub answered: Vec<NodeId>,
    /// Why what those answers released was not pushed to the agents it held.
    /// The answers stand, and each agent is handed its work by its next event.
    pub queue_push_failed: Option<String>,
}

impl WorkGraph {
    /// Raises the question asking the person to approve the settings change
    /// `calls` would make, on the board card `card`, with the agent's
    /// `reason`. Nothing is applied: the change waits for [`decide`].
    ///
    /// # Errors
    /// [`WorkError::NotASettingsRequest`] for an empty change; a reason over
    /// the body limit; otherwise as [`ask`](Self::ask).
    pub async fn ask_settings(
        &self,
        card: &NodeId,
        new: NewQuestion,
        request: AskedChange,
        limits: &WorkLimits,
    ) -> Result<WorkNode, WorkError> {
        let AskedChange {
            reason,
            calls,
            changes,
        } = request;
        if changes.is_empty() {
            return Err(WorkError::NotASettingsRequest {
                question: self.id_for(WorkNodeKind::Question, &new.key)?,
            });
        }
        let reason = reason
            .map(|r| r.trim().to_owned())
            .filter(|r| !r.is_empty());
        if let Some(reason) = &reason {
            limits.check_body("reason", reason)?;
        }
        let shown = changes.shown();
        let request = SettingsApproval::Request {
            reason,
            calls,
            changes,
            shown,
        };
        self.insert_question(card.clone(), Vec::new(), new, limits, &[], Some(request))
            .await
    }
}

/// Whom an item by `person` goes to when they pick no one: `asker` first
/// when it is a reply, then the declared default recipients
/// (`board.recipients`) less each in `off`, the defaults its card took off
/// ([`crate::taken_off`]), each by its current name, once, and
/// never `person`. The composer starts from the same list, so an item no one
/// picked for reaches whom the screen showed.
///
/// # Errors
/// A malformed `board.recipients` or `board.aliases` row, or a settings read
/// failure.
pub async fn declared_recipients(
    settings: &SettingsDb,
    person: &str,
    asker: Option<&str>,
    off: &[String],
) -> Result<Vec<String>, SettingsError> {
    let names = settings.board_names().await?;
    let defaults = settings
        .board_recipients()
        .await?
        .map(|r| r.default)
        .unwrap_or_default()
        .into_iter()
        .filter(|n| !off.iter().any(|o| names.current(o) == names.current(n)));
    let me = names.current(person);
    let mut to: Vec<String> = Vec::new();
    for name in asker.map(str::to_owned).into_iter().chain(defaults) {
        let current = names.current(&name);
        if current != me && !to.iter().any(|t| t == current) {
            to.push(current.to_owned());
        }
    }
    Ok(to)
}

/// Whom the answer recording `decision` on the request `asked` goes to: whom
/// the decision named, else whoever asked and the declared recipients, less
/// any the request's card took off.
///
/// The names a decision records were checked by the send rule when it was
/// made ([`crate::address_message`]). The fallback serves a decision recorded
/// with none; it reads no lock, so it is not checked here.
async fn answer_to(
    work: &WorkGraph,
    settings: &SettingsDb,
    decision: &DecidedRequest,
    asked: &WorkNode,
) -> Result<Vec<String>, WorkError> {
    let unread = |e: SettingsError| WorkError::SettingsDecision(Box::new(e));
    if let Some(to) = &decision.recipients {
        return Ok(to.clone());
    }
    let names = settings.board_names().await.map_err(unread)?;
    let mut off = Vec::new();
    for edge in work.edges_from(&asked.id).await? {
        if edge.kind == WorkEdgeKind::On {
            off = work.taken_off(&work.node(&edge.to).await?, &names).await?;
        }
    }
    declared_recipients(
        settings,
        crate::DEVELOPER,
        Some(asked.author.as_str()),
        &off,
    )
    .await
    .map_err(unread)
}

async fn answer_to_at(
    work: &WorkGraph,
    head: &WorkHead,
    settings: &SettingsDb,
    decision: &DecidedRequest,
    asked: &WorkNode,
    card_id: &NodeId,
) -> Result<Vec<String>, WorkError> {
    if let Some(to) = &decision.recipients {
        return Ok(to.clone());
    }
    let names = settings
        .board_names()
        .await
        .map_err(|e| WorkError::SettingsDecision(Box::new(e)))?;
    let mut off = Vec::new();
    let card = crate::decode(
        &work
            .storage
            .get_node_at(&work.scope, card_id, head.at())
            .await?,
    )?;
    {
        for removed in work.recipient_removals_at(&card.id, head.at()).await? {
            for name in removed {
                let current = names.current(&name);
                if !card.to.iter().any(|to| names.current(to) == current)
                    && !off.iter().any(|name| name == current)
                {
                    off.push(current.to_owned());
                }
            }
        }
    }
    declared_recipients(
        settings,
        crate::DEVELOPER,
        Some(asked.author.as_str()),
        &off,
    )
    .await
    .map_err(|e| WorkError::SettingsDecision(Box::new(e)))
}

/// At most this many settings are named in a denial; the rest are counted.
const DENIAL_NAMES: usize = 5;

/// The words of the answer that records `decided` on a request showing
/// `shown`. A denial names what was denied, then the person's words, so the
/// agent that asked has the whole of it in the answer.
#[must_use]
pub fn decision_words(decided: &DecidedRequest, shown: &[ShownChange]) -> String {
    answer_words(decided.approved, decided.comment.as_deref(), shown)
}

fn answer_words(approved: bool, comment: Option<&str>, shown: &[ShownChange]) -> String {
    if approved {
        return format!("Approved. {} applied.", changes_count(shown));
    }
    // Each setting once, by the name the person and the agent both read.
    let mut named: Vec<String> = Vec::new();
    for line in shown {
        let name = hylla_settings::setting_words(&line.setting).0;
        if !named.contains(&name) {
            named.push(name);
        }
    }
    let mut what = named
        .iter()
        .take(DENIAL_NAMES)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("; ");
    if named.len() > DENIAL_NAMES {
        what.push_str(&format!("; and {} more", named.len() - DENIAL_NAMES));
    }
    let head = if what.is_empty() {
        "Denied. Nothing was changed.".to_owned()
    } else {
        format!("Denied. Nothing was changed: {what}.")
    };
    match comment.map(str::trim) {
        Some(comment) if !comment.is_empty() => format!("{head}\n\n{comment}"),
        _ => head,
    }
}

/// The workflow event whose declared column a decided request's card goes
/// to: the request's work is complete, as a completed step's is.
///
/// Why an event and not a column name: the engine names only the events it
/// emits, and the user declares which column each event moves a card to, so
/// no column is compiled in. A board that declares no column for this event
/// refuses the decision loudly with [`WorkError::NoDecidedColumn`].
pub const DECIDED_EVENT: &str = "step_completed";

/// The column [`DECIDED_EVENT`] declares.
///
/// # Errors
/// [`WorkError::NoDecidedColumn`] when the event is not declared or names no
/// column; a `settings.db` read failure.
pub async fn decided_column(settings: &SettingsDb) -> Result<String, WorkError> {
    settings
        .vocab_event_get(DECIDED_EVENT)
        .await
        .map_err(|e| WorkError::SettingsDecision(Box::new(e)))?
        .and_then(|event| event.board_column)
        .ok_or(WorkError::NoDecidedColumn {
            event: DECIDED_EVENT,
        })
}

/// The person's `decision` on the settings request `question`, as
/// `developer`: `settings.db` records it with `to`, applying an approval
/// whole in the same transaction, then the answer is written to whom the
/// recorded decision names and the request's
/// card leaves Waiting on you for [`decided_column`] in the same write,
/// since it no longer waits on the person.
///
/// The card's body becomes the outcome ([`outcome_words`]) in that write.
///
/// A call gets `Ok` exactly when `settings.db` recorded its own decision,
/// whoever wrote the board's answer, or when it wrote the answer and its
/// decision equals the recorded one. Every other call gets
/// [`WorkError::AlreadyAnswered`], so every race has one or two `Ok`; a call
/// whose answer could not reach the board is told the decision is its own
/// ([`WorkError::DecidedBoardBehind`]'s `yours`) only when it was recorded. A decision `settings.db` already holds whose
/// answer never reached the board is written by the next call from what was
/// recorded, never applied twice: a resent Approve that finishes a recorded
/// approval gets `Ok`, a Deny that finishes it does not.
///
/// # Errors
/// [`WorkError::DecisionOnly`] when `developer` is not the person;
/// [`WorkError::NotASettingsRequest`]; [`WorkError::AlreadyAnswered`] for a
/// call that lost to an earlier decision;
/// [`WorkError::DecidedBoardBehind`] when the decision is recorded but its
/// answer could not reach the board, which [`finish_decided`] writes later;
/// [`WorkError::SettingsDecision`] carrying
/// [`SettingsError::ChangeStale`] when a setting changed since the request,
/// with nothing applied and no answer written.
pub async fn decide(
    work: &WorkGraph,
    settings: &SettingsDb,
    question: &NodeId,
    developer: &Author,
    decision: SettingsDecision,
    to: Vec<String>,
) -> Result<Decided, WorkError> {
    let recorded = record(work, settings, question, developer, decision, Some(to)).await?;
    settle_recorded(work, settings, question, developer, recorded).await
}

/// The second half of [`decide`]: writes the answer `recorded` holds, as
/// `developer`, and moves the card, for the decision [`record`] returned for
/// the same `question`. Between the two halves another call may decide the
/// same request and write its answer; this half then gets `Ok` exactly as
/// [`decide`] says.
///
/// # Errors
/// As [`decide`], less those only [`record`] returns.
async fn settle_recorded(
    work: &WorkGraph,
    settings: &SettingsDb,
    question: &NodeId,
    developer: &Author,
    recorded: Recorded,
) -> Result<Decided, WorkError> {
    let Recorded {
        asked,
        decision: recorded,
        own,
        same,
        ..
    } = recorded;
    let to = answer_to(work, settings, &recorded, &asked).await?;
    let Some(SettingsApproval::Request { shown, .. }) = &asked.settings_approval else {
        return Err(WorkError::NotASettingsRequest {
            question: question.clone(),
        });
    };
    let columns = crate::board_columns(settings)
        .await
        .map_err(|e| WorkError::SettingsDecision(Box::new(e)))?;
    let declared = columns.declared()?;
    let done = decided_column(settings).await?;
    let to_settle = Settling {
        columns: &columns,
        declared: &declared,
        done: &done,
    };
    // Every call writes the recorded decision's answer, so one whose earlier
    // call stopped before its answer reached the board is finished; the
    // answer's id is the question's, so of all of them one lands.
    let written = write_answer(work, &asked, shown, developer, &recorded, to, &to_settle).await;
    let (answer, wrote) = match written {
        Ok(answer) => (answer.id, true),
        Err(e) => match work.answer_of(question).await {
            Ok(Some(answer)) => (answer, false),
            // Decided in settings.db, yet the board still shows the ask:
            // said plainly, so no one reads the card as still waiting. This
            // call wrote no answer, so the decision is its own only when
            // settings.db recorded this call's.
            Ok(None) | Err(_) => {
                return Err(WorkError::DecidedBoardBehind {
                    question: question.clone(),
                    approved: recorded.approved,
                    yours: own,
                    source: Box::new(e),
                });
            }
        },
    };
    // The call settings.db recorded gets Ok whoever wrote the answer, so
    // every race has one. A call that finished the answer asking what was
    // recorded gets Ok too; every other call is told it was already answered.
    if !(own || (wrote && same)) {
        return Err(WorkError::AlreadyAnswered {
            question: question.clone(),
            answer,
        });
    }
    let queue_push_failed = push_decided(work, settings, question, developer)
        .await
        .err()
        .map(|e| e.to_string());
    Ok(Decided {
        answer: work.node(&answer).await?,
        decision: recorded,
        queue_push_failed,
    })
}

/// Hands over what a landed decision released: its question, now answered, and
/// the card the question is on, now in the column a decision leaves it. One
/// failing keeps nothing from the other, and the first failure is the one said.
async fn push_decided(
    work: &WorkGraph,
    settings: &SettingsDb,
    question: &NodeId,
    developer: &Author,
) -> Result<(), crate::board::BoardControlError> {
    let board = crate::board::Board::new(work, settings);
    let mut failed = board.release(question, developer).await.err();
    for edge in work.edges_from(question).await? {
        if edge.kind == crate::WorkEdgeKind::On
            && let Err(error) = board.release(&edge.to, developer).await
            && failed.is_none()
        {
            failed = Some(error);
        }
    }
    failed.map_or(Ok(()), Err)
}

/// A decision `settings.db` holds on a settings request, as [`record`] found
/// it, before anything reaches the board.
#[derive(Debug, Clone)]
pub struct Recorded {
    /// The request's question.
    pub asked: WorkNode,
    /// What `settings.db` holds.
    pub decision: DecidedRequest,
    /// `settings.db` recorded this call's decision, not an earlier one.
    pub own: bool,
    /// The held decision is the one this call asked for.
    pub same: bool,
    /// The id the answer has once on the board: keyed by the question, so it
    /// is known before it is written.
    pub answer_id: NodeId,
}

/// The person's `decision` on the settings request `question`, as
/// `developer`, recorded in `settings.db` alone with `to`, whom its answer
/// goes to (`None`: the declared recipients), applying an approval whole in
/// the same transaction. `work.db` is only read, so a write lock another
/// process holds on it never holds this up; the answer and the card's move
/// are [`finish_decided`]'s, which reads `to` from the same row, and until
/// they land every board read shows the decision ([`DecisionsAhead`]).
///
/// # Errors
/// As [`decide`], less [`WorkError::DecidedBoardBehind`]: nothing is written
/// to the board here.
pub async fn record(
    work: &WorkGraph,
    settings: &SettingsDb,
    question: &NodeId,
    developer: &Author,
    decision: SettingsDecision,
    to: Option<Vec<String>>,
) -> Result<Recorded, WorkError> {
    let asked = work.node(question).await?;
    if !developer.is_developer() {
        return Err(WorkError::DecisionOnly {
            question: question.clone(),
        });
    }
    let Some(SettingsApproval::Request { changes, shown, .. }) = &asked.settings_approval else {
        return Err(WorkError::NotASettingsRequest {
            question: question.clone(),
        });
    };
    if asked.kind != WorkNodeKind::Question {
        return Err(WorkError::NotASettingsRequest {
            question: question.clone(),
        });
    }
    if let Some(answer) = work.answer_of(question).await? {
        return Err(WorkError::AlreadyAnswered {
            question: question.clone(),
            answer,
        });
    }
    // Where the card goes once decided is read before anything is decided,
    // so a board that declares nowhere refuses the decision whole.
    let columns = crate::board_columns(settings)
        .await
        .map_err(|e| WorkError::SettingsDecision(Box::new(e)))?;
    let declared = columns.declared()?;
    let done = decided_column(settings).await?;
    declared.admit(&done)?;
    // Exactly one decision is recorded; a call that lost reads it.
    let asked_approval = matches!(decision, SettingsDecision::Approve);
    let asked_comment = match &decision {
        SettingsDecision::Approve => None,
        SettingsDecision::Deny { comment } => comment.clone(),
    };
    // The decision commits before the board catches up. Neither the answer nor
    // the fixed outcome (which replaces the card body) can carry references.
    let answer = answer_words(asked_approval, asked_comment.as_deref(), shown);
    developer
        .enforce_link_text(Some(settings), crate::check_link_text(None, &answer, []))
        .await?;
    for edge in work.edges_from(question).await? {
        if edge.kind == WorkEdgeKind::On {
            let card = work.node(&edge.to).await?;
            developer
                .enforce_link_text(
                    Some(settings),
                    crate::check_link_text(None, "", card.links.iter().map(|l| l.key.as_str())),
                )
                .await?;
        }
    }
    let (recorded, own) = match settings
        .settings_request_decide_to(question.as_str(), decision, changes, to)
        .await
    {
        Ok(decided) => (decided, true),
        Err(SettingsError::RequestDecided { .. }) => {
            (recorded_decision(settings, question).await?, false)
        }
        Err(e) => return Err(WorkError::SettingsDecision(Box::new(e))),
    };
    let same = recorded.approved == asked_approval
        && (recorded.approved || recorded.comment == asked_comment);
    let answer_id = work.answer_id_of(question).await?;
    Ok(Recorded {
        asked,
        decision: recorded,
        own,
        same,
        answer_id,
    })
}

/// Where a decided request's card goes, read once per decision.
struct Settling<'a> {
    columns: &'a crate::BoardColumns,
    declared: &'a crate::DeclaredColumns,
    done: &'a str,
}

/// The decision `settings.db` holds on `question`, which it says it holds.
async fn recorded_decision(
    settings: &SettingsDb,
    question: &NodeId,
) -> Result<DecidedRequest, WorkError> {
    settings
        .settings_request_decision(question.as_str())
        .await
        .map_err(|e| WorkError::SettingsDecision(Box::new(e)))?
        .ok_or_else(|| WorkError::Corrupt {
            id: question.clone(),
            reason: "settings.db said decided, then held no decision".to_owned(),
        })
}

/// Writes `recorded` as the answer to `asked`, which showed `shown`, to
/// `to`, moving the card where `settle` says in the same write.
///
/// Boxed, so each caller up to the catch-up's task holds a pointer rather than
/// copies of the answer's whole state: in a debug build those copies pass half
/// a 2 MiB worker stack.
fn write_answer(
    work: &WorkGraph,
    asked: &WorkNode,
    shown: &[ShownChange],
    developer: &Author,
    recorded: &DecidedRequest,
    to: Vec<String>,
    settle: &Settling<'_>,
) -> impl Future<Output = Result<WorkNode, WorkError>> {
    Box::pin(work.answer_settling(
        asked,
        developer.clone(),
        decision_words(recorded, shown),
        to,
        Some(SettingsApproval::Decision {
            approved: recorded.approved,
            comment: recorded.comment.clone(),
            changed: recorded.changed,
        }),
        Some(crate::Settle {
            column: settle.done,
            columns: settle.declared,
            line: format!(
                "{} Moved to {}.",
                if recorded.approved {
                    "Approved."
                } else {
                    "Denied."
                },
                settle.columns.shown(settle.done)
            ),
            private: settle.columns.private(),
            body: outcome_words(recorded, shown),
        }),
        crate::ItemLinks::none(),
    ))
}

/// A decision `settings.db` holds on a settings request whose answer the
/// board does not hold yet. `settings.db` is the truth about a decision, so
/// every board read shows this in place of the ask: the answer, the outcome
/// as the card's body, and the card in [`decided_column`], exactly as the
/// answer's own write will leave them.
#[derive(Debug, Clone)]
pub struct DecidedAhead {
    /// The request's question.
    pub question: NodeId,
    /// The card it is on.
    pub card: NodeId,
    /// Who asked.
    pub asker: String,
    /// Whom the answer goes to: whom the decision named, else the declared
    /// recipients.
    pub to: Vec<String>,
    /// The id the answer will have: it is keyed by the question, so the board
    /// shows now the id it will hold.
    pub answer_id: NodeId,
    /// What `settings.db` recorded.
    pub decision: DecidedRequest,
    /// The answer's words ([`decision_words`]).
    pub answer: String,
    /// The card's body once decided ([`outcome_words`]).
    pub outcome: String,
}

/// The settings requests open at one pin, each with the cards its `on` edges
/// name, in the order the store reads them
/// ([`hylla_storage::Storage::edges_by_ids_at`] states it): which decision can touch which
/// card, known before any decision is read. One read of their ids and one of
/// their `on` edges, with no body, never one per request; the store pages the
/// edge read by the ids it binds at once, as it pages every read by ids.
#[derive(Debug, Default)]
pub(crate) struct OpenRequests {
    /// Each open request, by id, with the cards it is on.
    on: BTreeMap<NodeId, Vec<NodeId>>,
}

impl OpenRequests {
    /// The requests open at `at` and the cards they are on.
    ///
    /// # Errors
    /// Storage failure.
    pub(crate) async fn read(
        work: &WorkGraph,
        at: hylla_model::Snapshot,
    ) -> Result<Self, WorkError> {
        use futures::TryStreamExt;

        let ids: Vec<NodeId> = work
            .storage
            .work_pending_request_ids(work.scope.clone(), at)
            .try_collect()
            .await?;
        Self::read_of(work, ids, at).await
    }

    /// The requests `ids`, open at `at`, and the cards they are on: one read
    /// of their `on` edges, and none when `ids` is empty.
    ///
    /// # Errors
    /// Storage failure.
    pub(crate) async fn read_of(
        work: &WorkGraph,
        ids: Vec<NodeId>,
        at: hylla_model::Snapshot,
    ) -> Result<Self, WorkError> {
        use futures::TryStreamExt;

        if ids.is_empty() {
            return Ok(Self::default());
        }
        let edges: Vec<hylla_model::Edge> = work
            .storage
            .edges_by_ids_at(
                &work.scope,
                &ids,
                false,
                &[WorkEdgeKind::On.as_str().to_owned()],
                at,
            )
            .try_collect()
            .await?;
        Ok(Self::from_edges(ids, edges))
    }

    /// The requests `ids` with the cards their `on` edges name, as `head`
    /// holds them, with no read. `head` is a view just read that holds each
    /// request's outgoing edges, as [`WorkGraph::narrow_head`] of `ids` holds
    /// them: in the order the store streams them, as [`Self::read_of`] reads
    /// them.
    pub(crate) fn held_in(head: &WorkHead, ids: Vec<NodeId>) -> Self {
        let edges = ids
            .iter()
            .flat_map(|id| head.held_edges_from(id))
            .cloned()
            .collect();
        Self::from_edges(ids, edges)
    }

    /// The requests `ids` with the cards the `on` edges among `edges` name,
    /// each request's in the order of `edges`.
    fn from_edges(ids: Vec<NodeId>, edges: Vec<hylla_model::Edge>) -> Self {
        let mut on: BTreeMap<NodeId, Vec<NodeId>> =
            ids.into_iter().map(|id| (id, Vec::new())).collect();
        for edge in edges {
            if edge.relation_kind.as_deref() == Some(WorkEdgeKind::On.as_str())
                && let Some(cards) = on.get_mut(&edge.from)
            {
                cards.push(edge.to);
            }
        }
        Self { on }
    }

    /// Takes out the requests whose first `on` edge names one of `cards`, in
    /// id order, each with that card: the card a decision is on is the one
    /// its request's first `on` edge names, as [`DecisionsAhead::read`] reads
    /// it. A second edge never takes a request, as its decision cannot touch
    /// the card that edge names.
    pub(crate) fn take_first_on(
        &mut self,
        cards: &BTreeSet<NodeId>,
    ) -> Vec<(NodeId, Option<NodeId>)> {
        self.take_where(|on| on.first().is_some_and(|card| cards.contains(card)))
    }

    /// Takes out every request left when a card that shows in `columns` can
    /// be moved by any of them: when it shows in the decided column `decided`,
    /// or that column is not known (`None`), as every decision then sends
    /// its card above it. A card that shows in no column takes none. Each
    /// comes with the card its first `on` edge names.
    pub(crate) fn take_rest_shown_in(
        &mut self,
        columns: &BTreeSet<String>,
        decided: Option<&str>,
    ) -> Vec<(NodeId, Option<NodeId>)> {
        if columns.is_empty() || decided.is_some_and(|done| !columns.contains(done)) {
            return Vec::new();
        }
        self.take_all()
    }

    /// Takes out every request left, in id order, each with the card its
    /// first `on` edge names.
    fn take_all(&mut self) -> Vec<(NodeId, Option<NodeId>)> {
        std::mem::take(&mut self.on)
            .into_iter()
            .map(|(id, on)| (id, on.into_iter().next()))
            .collect()
    }

    /// No request is left.
    pub(crate) fn is_empty(&self) -> bool {
        self.on.is_empty()
    }

    fn take_where(
        &mut self,
        on_cards: impl Fn(&[NodeId]) -> bool,
    ) -> Vec<(NodeId, Option<NodeId>)> {
        let taken: Vec<NodeId> = self
            .on
            .iter()
            .filter(|(_, on)| on_cards(on))
            .map(|(id, _)| id.clone())
            .collect();
        taken
            .into_iter()
            .map(|id| {
                let card = self.on.remove(&id).and_then(|on| on.into_iter().next());
                (id, card)
            })
            .collect()
    }
}

/// Every [`DecidedAhead`] on one view of the board.
#[derive(Debug, Clone, Default)]
pub struct DecisionsAhead {
    /// By question.
    pub by_question: BTreeMap<NodeId, DecidedAhead>,
    /// Where a decided request's card goes; `Some` whenever any is ahead.
    pub column: Option<String>,
}

impl DecisionsAhead {
    /// The decisions `settings.db` holds on the open settings requests in
    /// `head`. `settings.db` reads alone, one per open request and the
    /// declared recipients for a decision that named no one: no write, and no
    /// wait on `work.db`'s write lock. `work.db` reads the requests' ids,
    /// then, only when one holds a decision, the edges that name the cards of
    /// all those decided at once, never one read per request.
    ///
    /// # Errors
    /// A malformed row; a decision on a board that no longer declares
    /// [`decided_column`]; a `settings.db` read failure.
    pub async fn read(
        work: &WorkGraph,
        head: &WorkHead,
        settings: &SettingsDb,
    ) -> Result<Self, WorkError> {
        use futures::TryStreamExt;

        let ids: Vec<NodeId> = work
            .storage
            .work_pending_request_ids(work.scope.clone(), head.at())
            .try_collect()
            .await?;
        Self::read_of(work, head, settings, ids).await
    }

    /// [`Self::read`] of the open requests `ids`, which the caller read at
    /// `head`'s pin.
    ///
    /// # Errors
    /// As [`Self::read`].
    pub(crate) async fn read_of(
        work: &WorkGraph,
        head: &WorkHead,
        settings: &SettingsDb,
        ids: Vec<NodeId>,
    ) -> Result<Self, WorkError> {
        let decided = Self::decisions_of(settings, ids).await?;
        let decided_ids = decided.iter().map(|(id, _)| id.clone()).collect();
        let open = OpenRequests::read_of(work, decided_ids, head.at()).await?;
        Self::of_decided(work, head, settings, decided, open).await
    }

    /// [`Self::read_of`] where `head` is the view [`WorkGraph::narrow_head`]
    /// read of the open requests `ids`: it already holds the edges that name
    /// their cards, so they are not read again.
    ///
    /// # Errors
    /// As [`Self::read`].
    pub(crate) async fn read_held(
        work: &WorkGraph,
        head: &WorkHead,
        settings: &SettingsDb,
        ids: Vec<NodeId>,
    ) -> Result<Self, WorkError> {
        let decided = Self::decisions_of(settings, ids).await?;
        let decided_ids = decided.iter().map(|(id, _)| id.clone()).collect();
        let open = OpenRequests::held_in(head, decided_ids);
        Self::of_decided(work, head, settings, decided, open).await
    }

    /// The decisions `settings.db` holds on the requests `ids`, in their order.
    async fn decisions_of(
        settings: &SettingsDb,
        ids: Vec<NodeId>,
    ) -> Result<Vec<(NodeId, DecidedRequest)>, WorkError> {
        let mut decided = Vec::new();
        for id in ids {
            if let Some(decision) = settings
                .settings_request_decision(id.as_str())
                .await
                .map_err(|e| WorkError::SettingsDecision(Box::new(e)))?
            {
                decided.push((id, decision));
            }
        }
        Ok(decided)
    }

    /// The decisions `decided` on the cards `open` holds for their requests.
    async fn of_decided(
        work: &WorkGraph,
        head: &WorkHead,
        settings: &SettingsDb,
        decided: Vec<(NodeId, DecidedRequest)>,
        mut open: OpenRequests,
    ) -> Result<Self, WorkError> {
        let mut cards: BTreeMap<NodeId, Option<NodeId>> = open.take_all().into_iter().collect();
        let mut ahead = Self::default();
        for (id, decision) in decided {
            let card = cards.remove(&id).flatten();
            ahead
                .add_decided(work, head, settings, id, decision, card)
                .await?;
        }
        Ok(ahead)
    }

    /// [`Self::read`] of the decisions on `cards` alone. A decision's row is keyed by
    /// its request and the request's own edge names its card, so a call touching one
    /// card never reads, and never fails on, a decision about another. Which card
    /// each open request is on is read at once for all of them: their ids, and the
    /// edges that name their cards, never one read per request. No card asked reads
    /// nothing. A declared column is read only when one of `cards` holds a decision.
    ///
    /// # Errors
    /// As [`Self::read`], for a decision on one of `cards`; a request's edge row that
    /// cannot be read, which no card can be blamed for.
    pub async fn read_on_cards(
        work: &WorkGraph,
        head: &WorkHead,
        settings: &SettingsDb,
        cards: &BTreeSet<NodeId>,
    ) -> Result<Self, WorkError> {
        if cards.is_empty() {
            return Ok(Self::default());
        }
        let open = OpenRequests::read(work, head.at()).await?;
        Self::read_on_cards_in(work, head, settings, open, cards).await
    }

    /// [`Self::read_on_cards`] of the open requests `open`, which the caller
    /// read at `head`'s pin.
    ///
    /// # Errors
    /// As [`Self::read_on_cards`].
    pub(crate) async fn read_on_cards_in(
        work: &WorkGraph,
        head: &WorkHead,
        settings: &SettingsDb,
        mut open: OpenRequests,
        cards: &BTreeSet<NodeId>,
    ) -> Result<Self, WorkError> {
        let mut ahead = Self::default();
        let on = open.take_first_on(cards);
        ahead.add_requests(work, head, settings, on).await?;
        Ok(ahead)
    }

    /// Adds the decisions `settings.db` holds on the open settings requests
    /// `requests`, each read as [`Self::read`] reads it, on the card
    /// [`OpenRequests`] holds for it: the card that took it is the card its
    /// decision is on, with no second read to disagree.
    ///
    /// # Errors
    /// As [`Self::read`].
    pub(crate) async fn add_requests(
        &mut self,
        work: &WorkGraph,
        head: &WorkHead,
        settings: &SettingsDb,
        requests: Vec<(NodeId, Option<NodeId>)>,
    ) -> Result<(), WorkError> {
        for (id, card) in requests {
            self.add_request(work, head, settings, id, card).await?;
        }
        Ok(())
    }

    /// Adds the decision `settings.db` holds on the open settings request `id`,
    /// on `card`, when it holds one and `head` holds no answer to it.
    async fn add_request(
        &mut self,
        work: &WorkGraph,
        head: &WorkHead,
        settings: &SettingsDb,
        id: NodeId,
        card: Option<NodeId>,
    ) -> Result<(), WorkError> {
        let Some(decision) = settings
            .settings_request_decision(id.as_str())
            .await
            .map_err(|e| WorkError::SettingsDecision(Box::new(e)))?
        else {
            return Ok(());
        };
        self.add_decided(work, head, settings, id, decision, card)
            .await
    }

    /// Adds `decision`, which `settings.db` holds on the open settings request
    /// `id`, on `card`, when `head` holds no answer to it.
    async fn add_decided(
        &mut self,
        work: &WorkGraph,
        head: &WorkHead,
        settings: &SettingsDb,
        id: NodeId,
        decision: DecidedRequest,
        card: Option<NodeId>,
    ) -> Result<(), WorkError> {
        let row = work
            .storage
            .get_node_at(&work.scope, &id, head.at())
            .await?;
        let question = crate::decode(&row)?;
        let Some(SettingsApproval::Request { shown, .. }) = &question.settings_approval else {
            return Ok(());
        };
        if !head.sources_into(&id, WorkEdgeKind::Answers).is_empty() {
            return Ok(());
        }
        let Some(card) = card else {
            return Ok(());
        };
        if self.column.is_none() {
            self.column = Some(decided_column(settings).await?);
        }
        self.by_question.insert(
            id.clone(),
            DecidedAhead {
                // The name is the store's, so `id_for` refusing it is damage
                // on this row and not a mistake a caller can fix.
                answer_id: work
                    .id_for(WorkNodeKind::Answer, row.core.name.as_str())
                    .map_err(|error| WorkError::Corrupt {
                        id: id.clone(),
                        reason: format!("the stored name makes no answer id: {error}"),
                    })?,
                answer: decision_words(&decision, shown),
                outcome: outcome_words(&decision, shown),
                to: answer_to_at(work, head, settings, &decision, &question, &card).await?,
                asker: question.author.as_str().to_owned(),
                question: id,
                card,
                decision,
            },
        );
        Ok(())
    }

    /// Nothing is ahead of the board.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_question.is_empty()
    }

    /// The decision ahead on `question`, if any.
    #[must_use]
    pub fn on_question(&self, question: &NodeId) -> Option<&DecidedAhead> {
        self.by_question.get(question)
    }

    /// The latest decision ahead on `card`, whose outcome its body shows. "Latest"
    /// compares the parsed times ([`hylla_settings::rfc3339_instant`]), then the
    /// question ids; a time that does not parse never wins over one that does.
    #[must_use]
    pub fn on_card(&self, card: &NodeId) -> Option<&DecidedAhead> {
        self.by_question
            .values()
            .filter(|d| d.card == *card)
            .max_by_key(|d| {
                (
                    hylla_settings::rfc3339_instant(&d.decision.decided_at),
                    &d.question,
                )
            })
    }

    /// Every card a decision is ahead on.
    #[must_use]
    pub fn cards(&self) -> BTreeSet<NodeId> {
        self.by_question.values().map(|d| d.card.clone()).collect()
    }

    /// The column board card `card` shows in, given the column it holds:
    /// [`decided_column`] when a decision is ahead on it. A run's card has no
    /// column of its own and none is given it.
    #[must_use]
    pub fn column_of<'a>(&'a self, card: &NodeId, holds: Option<&'a str>) -> Option<&'a str> {
        match (holds, self.on_card(card), &self.column) {
            (Some(_), Some(_), Some(done)) => Some(done.as_str()),
            (holds, _, _) => holds,
        }
    }

    /// `order` as the board reads once every answer ahead lands: a card that
    /// moves leaves the column it is in and enters [`Self::column`] on top,
    /// under its pinned cards (on top of them when pinned itself), where the
    /// answer's write puts it.
    ///
    /// # Errors
    /// A card the order names with no open row in `head`.
    pub fn reorder(&self, head: &WorkHead, order: &mut BoardOrder) -> Result<(), WorkError> {
        self.reorder_with(order, |id| {
            let node = head.node_ref(id)?;
            Ok((node.column.clone(), node.archived, node.pinned))
        })
    }

    /// Applies decision moves using compact card facts at the order's pin.
    ///
    /// # Errors
    /// A card named by the order or a decision has no current fact row.
    pub fn reorder_from_facts(
        &self,
        facts: &[hylla_storage::WorkCardFacts],
        order: &mut BoardOrder,
    ) -> Result<(), WorkError> {
        let entries: BTreeMap<_, _> = facts
            .iter()
            .map(|fact| (&fact.id, crate::head::OrderEntry::from(fact)))
            .collect();
        self.reorder_from_entries(&entries, order)
    }

    /// Applies decision moves using what order reads of each card at the order's
    /// pin, from full facts or from a column's order read alike.
    ///
    /// # Errors
    /// A card named by the order or a decision has no entry.
    pub(crate) fn reorder_from_entries(
        &self,
        entries: &BTreeMap<&NodeId, crate::head::OrderEntry<'_>>,
        order: &mut BoardOrder,
    ) -> Result<(), WorkError> {
        self.reorder_with(order, |id| {
            let entry = entries.get(id).ok_or_else(|| WorkError::Corrupt {
                id: id.clone(),
                reason: "ordered card has no compact fact row".into(),
            })?;
            Ok((
                entry.column.map(str::to_owned),
                entry.archived_since.is_some(),
                entry.pinned,
            ))
        })
    }

    fn reorder_with(
        &self,
        order: &mut BoardOrder,
        card_flags: impl Fn(&NodeId) -> Result<(Option<String>, bool, bool), WorkError>,
    ) -> Result<(), WorkError> {
        let Some(done) = &self.column else {
            return Ok(());
        };
        for card in self.cards() {
            let (column, archived, pinned) = card_flags(&card)?;
            let Some(from) = &column else {
                continue;
            };
            if archived || from == done {
                continue;
            }
            for list in order.columns.values_mut() {
                list.retain(|id| *id != card);
            }
            let list = order.columns.entry(done.clone()).or_default();
            let at = if pinned {
                0
            } else {
                let mut pinned = 0;
                for id in list.iter() {
                    if !card_flags(id)?.2 {
                        break;
                    }
                    pinned += 1;
                }
                pinned
            };
            list.insert(at, card);
        }
        order.columns.retain(|_, list| !list.is_empty());
        Ok(())
    }
}

/// Finishes every settings request `settings.db` holds a decision on whose
/// answer is not on the board yet, because the process stopped between the
/// two writes or `work.db` was held when the answer was written: the
/// recorded answer is written, as `developer`, to whom the decision's own
/// row names (the declared recipients when it names no one), and the card
/// leaves Waiting on you, exactly as the decision would have. Nothing is
/// applied again; `settings.db` already holds it. A host runs it at start and
/// after each decision or answer, once, and never holds anyone waiting on it:
/// until it lands, every board read shows the decision from `settings.db`
/// ([`DecisionsAhead`]).
///
/// Returns the questions it answered. Another process finishing the same
/// request first is no failure: its answer is the one. A push that fails once
/// its answer has landed fails nothing the answer did, so the outcome says it.
///
/// # Errors
/// A board that declares no column for [`DECIDED_EVENT`]; storage or
/// `settings.db` failures; a write refused for any reason but an answer
/// already there.
pub async fn finish_decided(
    work: &WorkGraph,
    settings: &SettingsDb,
    developer: &Author,
) -> Result<FinishedDecisions, WorkError> {
    use futures::TryStreamExt;

    // A serve runs this at every start, so it reads the open requests first
    // and then only the rows they name: their questions, the edges out of them
    // and into them, and the cards they stand on.
    let at = work.high_water().await?;
    let pending: Vec<NodeId> = work
        .storage
        .work_pending_request_ids(work.scope.clone(), at)
        .try_collect()
        .await?;
    if pending.is_empty() {
        return Ok(FinishedDecisions::default());
    }
    let head = work.narrow_head(Vec::new(), pending.clone(), at).await?;
    let ahead = DecisionsAhead::read_held(work, &head, settings, pending).await?;
    if ahead.is_empty() {
        return Ok(FinishedDecisions::default());
    }
    let mut unfinished = Vec::new();
    for (id, decided) in ahead.by_question {
        unfinished.push((head.node(&id)?, decided.decision, decided.to));
    }
    let columns = crate::board_columns(settings)
        .await
        .map_err(|e| WorkError::SettingsDecision(Box::new(e)))?;
    let declared = columns.declared()?;
    let done = decided_column(settings).await?;
    declared.admit(&done)?;
    let settle = Settling {
        columns: &columns,
        declared: &declared,
        done: &done,
    };
    let mut finished = FinishedDecisions::default();
    for (question, recorded, to) in unfinished {
        let Some(SettingsApproval::Request { shown, .. }) = &question.settings_approval else {
            continue;
        };
        match write_answer(work, &question, shown, developer, &recorded, to, &settle).await {
            Ok(_) => {
                finished.answered.push(question.id.clone());
                if let Err(e) = push_decided(work, settings, &question.id, developer).await {
                    finished
                        .queue_push_failed
                        .get_or_insert_with(|| e.to_string());
                }
            }
            Err(e) => {
                if work.answer_of(&question.id).await?.is_none() {
                    return Err(e);
                }
            }
        }
    }
    Ok(finished)
}

/// How many changes, as the person was shown them.
fn changes_count(shown: &[ShownChange]) -> String {
    let n = shown.len();
    format!("{n} {}", if n == 1 { "change" } else { "changes" })
}

/// What a decided request's card says from then on, in place of the ask,
/// counting the changes as the request showed them.
#[must_use]
pub fn outcome_words(decided: &DecidedRequest, shown: &[ShownChange]) -> String {
    if decided.approved {
        format!("Approved: {} applied.", changes_count(shown))
    } else {
        "Denied: nothing changed.".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str) -> NodeId {
        serde_json::from_value(serde_json::json!(id)).expect("a node id")
    }

    fn decided(question: &str, decided_at: &str) -> DecidedAhead {
        DecidedAhead {
            question: node(question),
            card: node("card"),
            asker: "builder-1".to_owned(),
            to: Vec::new(),
            answer_id: node(&format!("answer-{question}")),
            decision: DecidedRequest {
                request: question.to_owned(),
                approved: true,
                comment: None,
                changed: 1,
                decided_at: decided_at.to_owned(),
                recipients: None,
            },
            answer: String::new(),
            outcome: String::new(),
        }
    }

    /// A case of taking requests by their first card: its name, the cards
    /// asked, and each request taken with the card it holds.
    type FirstCase = (
        &'static str,
        &'static [&'static str],
        &'static [(&'static str, &'static str)],
    );

    /// A case of a one-card read: its name, the card its request is on, the
    /// columns the card shows in, the decided column, and whether it reads the
    /// request.
    type ReadCase = (
        &'static str,
        &'static str,
        &'static [&'static str],
        Option<&'static str>,
        bool,
    );

    fn edge(from: &str, kind: &str, to: &str) -> hylla_model::Edge {
        hylla_model::Edge {
            from: node(from),
            to: node(to),
            edge_family: hylla_model::EdgeFamily::DependsOn,
            relation_kind: Some(kind.into()),
            scope: hylla_model::Scope::Artifact(hylla_model::ArtifactRef {
                artifact_id: "hylla.work".into(),
                branch: "main".into(),
            }),
            algo_provenance: "human-curated".into(),
            confidence: 1.0,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: hylla_model::SnapshotWindow::open(hylla_model::Snapshot::new(1)),
        }
    }

    fn open(requests: &[&str], edges: &[(&str, &str, &str)]) -> OpenRequests {
        OpenRequests::from_edges(
            requests.iter().map(|id| node(id)).collect(),
            edges
                .iter()
                .map(|(from, kind, to)| edge(from, kind, to))
                .collect(),
        )
    }

    fn cards(ids: &[&str]) -> BTreeSet<NodeId> {
        ids.iter().map(|id| node(id)).collect()
    }

    /// A request is on the cards its `on` edges name, in the order they are
    /// read: its first names the card its decision is on, and only that card
    /// takes it, held with it. An edge of another kind, or from a request not
    /// open, names nothing; a request with no `on` edge holds no card.
    #[test]
    fn a_request_is_on_the_cards_its_on_edges_name_and_its_decision_on_the_first() {
        let edges = [
            ("q-two", "on", "card-b"),
            ("q-two", "on", "card-a"),
            ("q-refs", "refs", "card-a"),
            ("q-gone", "on", "card-a"),
        ];
        let requests = ["q-two", "q-refs", "q-none"];
        let cases: [FirstCase; 4] = [
            ("by the second card", &["card-a"], &[]),
            ("by the first card", &["card-b"], &[("q-two", "card-b")]),
            (
                "by both cards",
                &["card-a", "card-b"],
                &[("q-two", "card-b")],
            ),
            ("a card no edge names", &["card-c"], &[]),
        ];
        for (name, on, expected) in cases {
            let mut open = open(&requests, &edges);
            let taken = open.take_first_on(&cards(on));
            let held: Vec<(NodeId, Option<NodeId>)> = expected
                .iter()
                .map(|(id, card)| (node(id), Some(node(card))))
                .collect();
            assert_eq!(taken, held, "{name}");
            let left: Vec<&str> = requests
                .iter()
                .copied()
                .filter(|id| !expected.iter().any(|(taken, _)| taken == id))
                .collect();
            assert_eq!(
                open.on.keys().cloned().collect::<BTreeSet<_>>(),
                cards(&left),
                "{name}: what is left"
            );
        }
        let mut open = open(&requests, &edges);
        let todo = BTreeSet::from(["todo".to_owned()]);
        assert_eq!(
            open.take_rest_shown_in(&todo, None),
            vec![
                (node("q-none"), None),
                (node("q-refs"), None),
                (node("q-two"), Some(node("card-b"))),
            ],
            "the rest, each with its first card"
        );
    }

    /// Which open requests a one-card read reads the decisions of, step by
    /// step as it reads them: those on the card, then those on a card of a
    /// column it shows in, then the rest only when the card shows in the
    /// decided column or that column is unknown. A card that shows in no
    /// column, as an archived one, reads none of the rest.
    #[test]
    fn a_one_card_read_reads_the_requests_that_can_move_its_card() {
        let cases: [ReadCase; 7] = [
            ("on the card", "card", &["todo"], Some("done"), true),
            (
                "on a card of a column it shows in",
                "beside",
                &["todo"],
                Some("done"),
                true,
            ),
            (
                "elsewhere, the card in the decided column",
                "far",
                &["todo", "done"],
                Some("done"),
                true,
            ),
            (
                "elsewhere, the card only in the decided column",
                "far",
                &["done"],
                Some("done"),
                true,
            ),
            (
                "elsewhere, the decided column unknown",
                "far",
                &["todo"],
                None,
                true,
            ),
            ("elsewhere otherwise", "far", &["todo"], Some("done"), false),
            ("elsewhere, the card in no column", "far", &[], None, false),
        ];
        for (name, on, columns, decided, read) in cases {
            let mut open = open(&["q-1"], &[("q-1", "on", on)]);
            let columns: BTreeSet<String> = columns.iter().map(|c| (*c).to_owned()).collect();
            let mut taken = open.take_first_on(&cards(&["card"]));
            taken.extend(open.take_first_on(&cards(&["beside"])));
            taken.extend(open.take_rest_shown_in(&columns, decided));
            let expected = if read {
                vec![(node("q-1"), Some(node(on)))]
            } else {
                Vec::new()
            };
            assert_eq!(taken, expected, "{name}");
            assert_eq!(open.is_empty(), read, "{name}: what is left");
        }
    }

    fn ahead(all: [DecidedAhead; 2]) -> DecisionsAhead {
        DecisionsAhead {
            by_question: all.into_iter().map(|d| (d.question.clone(), d)).collect(),
            column: None,
        }
    }

    /// The clock writes a time with its trailing zeros cut, so two times within
    /// one second can differ in length and their text order is not their time
    /// order. The latest decision wins by its time; on one instant the question
    /// last in order wins; a time that does not parse never wins over one that
    /// does. Each case's older decision has the larger question id, so a pick
    /// that missed the time would choose it.
    #[test]
    fn the_latest_decision_on_a_card_is_latest_by_time_not_by_text() {
        let at = |nanos: u32| {
            time::OffsetDateTime::new_utc(
                time::Date::from_calendar_date(2026, time::Month::December, 1).expect("date"),
                time::Time::from_hms_nano(10, 0, 0, nanos).expect("time"),
            )
            .format(&time::format_description::well_known::Rfc3339)
            .expect("format")
        };
        assert!(
            at(123_450_000).ends_with(":00.12345Z"),
            "the clock cuts zeros"
        );
        for (case, older, newer) in [
            (
                "a whole second, then half a second on",
                at(0),
                at(500_000_000),
            ),
            (
                "a microsecond that ends in zero",
                at(123_450_000),
                at(123_457_000),
            ),
            ("one nanosecond apart", at(100), at(101)),
            ("a time that does not parse", "not a time".to_owned(), at(0)),
        ] {
            let ahead = ahead([decided("q-9", &older), decided("q-2", &newer)]);
            let latest = ahead.on_card(&node("card")).expect("a decision");
            assert_eq!(latest.question, node("q-2"), "{case}");
        }
        let ahead = ahead([decided("q-2", &at(7)), decided("q-9", &at(7))]);
        let latest = ahead.on_card(&node("card")).expect("a decision");
        assert_eq!(latest.question, node("q-9"), "one instant");
    }

    /// The Approve's caller has recorded its decision and has not yet written
    /// its answer when a Deny arrives, finds the approval recorded, and writes
    /// that answer itself. The Approve settings.db recorded still gets its `Ok`
    /// and the Deny is told it was already answered: never zero `Ok`. The two
    /// halves of the Approve's call ([`record`], then [`settle_recorded`]) set
    /// the order, so the Deny always writes first.
    #[tokio::test]
    async fn a_deny_that_finishes_a_recorded_approve_leaves_the_approve_its_ok() {
        use crate::{AskedChange, NewCard};
        use camino::Utf8PathBuf;
        use hylla_config::{
            Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML,
        };

        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
        cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
        let dir = tempfile::tempdir().expect("tempdir");
        let work_db = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let settings_db = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let work = WorkGraph::open_at(&work_db, &cascade)
            .await
            .expect("work.db");
        let settings = SettingsDb::open(settings_db.clone())
            .await
            .expect("settings.db");
        // The Deny comes from another host (the phone's desktop, a devserver):
        // its own handles on the same two files.
        let other_work = WorkGraph::open_at(&work_db, &cascade)
            .await
            .expect("a second handle on work.db");
        let other_settings = SettingsDb::open(settings_db)
            .await
            .expect("a second handle on settings.db");
        let limits = WorkLimits::resolve(&cascade).expect("limits");
        let who = |name: &str| Author::new(name).expect("author");

        // The request's card as the MCP gate puts it: in the board's first
        // column that asks the person, placed in that column's order.
        let copy = settings.scratch_copy().await.expect("copy");
        copy.db()
            .setting_set("probe.held", &serde_json::json!(true))
            .await
            .expect("write the copy");
        let changes = copy.changes().await.expect("compare");
        let columns = crate::board_columns(&settings).await.expect("columns");
        let waiting = columns
            .list()
            .iter()
            .find(|c| c.needs_human)
            .expect("a column asks the person")
            .name
            .clone();
        let card = work
            .create_card(
                NewCard {
                    key: "card-held".to_owned(),
                    author: who("orch"),
                    title: "Change setting: Probe".to_owned(),
                    column: waiting.clone(),
                    body: "orch asks to change settings.".to_owned(),
                    to: Vec::new(),
                },
                &columns.declared().expect("declared"),
            )
            .await
            .expect("card");
        crate::Board::new(&work, &settings)
            .place(&card, &who("developer"), &waiting, Some(0))
            .await
            .expect("placed in its column's order");
        let question = work
            .ask_settings(
                &card.id,
                NewQuestion {
                    key: "held".to_owned(),
                    author: who("orch"),
                    title: "Approve changing Probe?".to_owned(),
                    body: "One setting.".to_owned(),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: None,
                },
                AskedChange {
                    reason: None,
                    calls: Vec::new(),
                    changes,
                },
                &limits,
            )
            .await
            .expect("ask");

        // The person on each host, told apart by the writer id each answer
        // stores: the answer goes to whom the recorded Approve named whichever
        // host writes it, so the id is what says which one did.
        let approver = who("developer").with_id("approve-host");
        let denier = who("developer").with_id("deny-host");
        let recorded = record(
            &work,
            &settings,
            &question.id,
            &approver,
            SettingsDecision::Approve,
            Some(vec!["approver".to_owned()]),
        )
        .await
        .expect("the Approve is recorded");
        assert!(recorded.own, "settings.db recorded the Approve's own call");
        let denied = decide(
            &other_work,
            &other_settings,
            &question.id,
            &denier,
            SettingsDecision::Deny {
                comment: Some("no".to_owned()),
            },
            vec!["denier".to_owned()],
        )
        .await;
        let Err(WorkError::AlreadyAnswered { answer, .. }) = denied else {
            panic!("the Deny lost to the recorded Approve: {denied:?}");
        };
        let on_board = work.node(&answer).await.expect("answer");
        assert_eq!(
            on_board.author.id(),
            Some("deny-host"),
            "the Deny wrote the answer, the case under test"
        );
        let approved = settle_recorded(&work, &settings, &question.id, &approver, recorded)
            .await
            .expect("the recorded Approve gets its Ok");
        assert!(approved.decision.approved);
        assert_eq!(answer, approved.answer.id, "one answer");
        assert!(
            matches!(
                on_board.settings_approval,
                Some(SettingsApproval::Decision { approved: true, .. })
            ),
            "{on_board:?}"
        );
        assert_eq!(
            work.node(&card.id).await.expect("card").body,
            "Approved: 1 change applied."
        );
        assert_eq!(
            on_board.to,
            vec!["approver".to_owned()],
            "to whom the recorded decision named, whoever wrote it"
        );
    }
}
