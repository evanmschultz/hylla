//! A settings change an agent asks for is a question on the board, and the
//! person's Approve or Deny is its answer (DL-483 item 3, DL-631 item 2).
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
/// ([`crate::taken_off`], DL-694 item 1), each by its current name, once, and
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
    if hylla_settings::timed_ask_refused(decided, shown) {
        return hylla_settings::TIMED_ASK_ENDED.to_owned();
    }
    if decided.approved {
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
    match decided.comment.as_deref().map(str::trim) {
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
/// card leaves Waiting on you for [`decided_column`] in the same write
/// (DL-561), since it no longer waits on the person.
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
/// with nothing applied and no answer written; or carrying
/// [`SettingsError::TimedAskEnded`] when a yes came after the end of the timed
/// shape it asks for, with nothing applied and the refusal answered.
pub async fn decide(
    work: &WorkGraph,
    settings: &SettingsDb,
    question: &NodeId,
    developer: &Author,
    decision: SettingsDecision,
    to: Vec<String>,
) -> Result<Decided, WorkError> {
    let recording = record(work, settings, question, developer, decision, Some(to)).await;
    let Recorded {
        asked,
        decision: recorded,
        own,
        same,
        ..
    } = match recording {
        // The refusal is recorded as the decision, and the session that asked
        // hears it only once its answer is on the board.
        Err(WorkError::SettingsDecision(refused))
            if matches!(*refused, SettingsError::TimedAskEnded) =>
        {
            finish_decided(work, settings, developer).await?;
            return Err(WorkError::SettingsDecision(refused));
        }
        other => other?,
    };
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
    let Some(SettingsApproval::Request { changes, .. }) = &asked.settings_approval else {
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
async fn write_answer(
    work: &WorkGraph,
    asked: &WorkNode,
    shown: &[ShownChange],
    developer: &Author,
    recorded: &DecidedRequest,
    to: Vec<String>,
    settle: &Settling<'_>,
) -> Result<WorkNode, WorkError> {
    work.answer_settling(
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
                } else if hylla_settings::timed_ask_refused(recorded, shown) {
                    "The time had ended."
                } else {
                    "Denied."
                },
                settle.columns.shown(settle.done)
            ),
            private: settle.columns.private(),
            body: outcome_words(recorded, shown),
        }),
        crate::ItemLinks::none(),
    )
    .await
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

/// The card the settings request `id` is on in `head`, if its edge is open there.
async fn request_card(
    work: &WorkGraph,
    head: &WorkHead,
    id: &NodeId,
) -> Result<Option<NodeId>, WorkError> {
    use futures::TryStreamExt;

    let edges: Vec<hylla_model::Edge> = work
        .storage
        .edges(hylla_model::EdgeQuery {
            scope: Some(work.scope.clone()),
            from: Some(id.clone()),
            snapshot: Some(hylla_model::SnapshotPredicate::At(head.at())),
            ..hylla_model::EdgeQuery::default()
        })
        .try_collect()
        .await?;
    Ok(edges
        .into_iter()
        .find(|e| e.relation_kind.as_deref() == Some(WorkEdgeKind::On.as_str()))
        .map(|e| e.to))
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
    /// wait on `work.db`'s write lock.
    ///
    /// # Errors
    /// A malformed row; a decision on a board that no longer declares
    /// [`decided_column`]; a `settings.db` read failure.
    pub async fn read(
        work: &WorkGraph,
        head: &WorkHead,
        settings: &SettingsDb,
    ) -> Result<Self, WorkError> {
        Self::read_where(work, head, settings, None).await
    }

    /// [`Self::read`] of the decisions on `cards` alone. A decision's row is keyed by
    /// its request and the request's own edge names its card, so a call touching one
    /// card never reads, and never fails on, a decision about another. A declared
    /// column is read only when one of `cards` holds a decision.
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
        Self::read_where(work, head, settings, Some(cards)).await
    }

    async fn read_where(
        work: &WorkGraph,
        head: &WorkHead,
        settings: &SettingsDb,
        only: Option<&BTreeSet<NodeId>>,
    ) -> Result<Self, WorkError> {
        use futures::TryStreamExt;

        let mut ahead = Self::default();
        let ids: Vec<NodeId> = work
            .storage
            .work_pending_request_ids(work.scope.clone(), head.at())
            .try_collect()
            .await?;
        for id in ids {
            if let Some(cards) = only
                && !request_card(work, head, &id)
                    .await?
                    .is_some_and(|card| cards.contains(&card))
            {
                continue;
            }
            let Some(decision) = settings
                .settings_request_decision(id.as_str())
                .await
                .map_err(|e| WorkError::SettingsDecision(Box::new(e)))?
            else {
                continue;
            };
            let row = work
                .storage
                .get_node_at(&work.scope, &id, head.at())
                .await?;
            let question = crate::decode(&row)?;
            let Some(SettingsApproval::Request { shown, .. }) = &question.settings_approval else {
                continue;
            };
            if !head.sources_into(&id, WorkEdgeKind::Answers).is_empty() {
                continue;
            }
            let Some(card) = request_card(work, head, &id).await? else {
                continue;
            };
            if ahead.column.is_none() {
                ahead.column = Some(decided_column(settings).await?);
            }
            ahead.by_question.insert(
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
        }
        Ok(ahead)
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

    /// The latest decision ahead on `card`, whose outcome its body shows.
    #[must_use]
    pub fn on_card(&self, card: &NodeId) -> Option<&DecidedAhead> {
        self.by_question
            .values()
            .filter(|d| d.card == *card)
            .max_by(|a, b| a.decision.decided_at.cmp(&b.decision.decided_at))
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
        let by_id: BTreeMap<_, _> = facts.iter().map(|fact| (&fact.id, fact)).collect();
        self.reorder_with(order, |id| {
            let fact = by_id.get(id).ok_or_else(|| WorkError::Corrupt {
                id: id.clone(),
                reason: "ordered card has no compact fact row".into(),
            })?;
            Ok((fact.column.clone(), fact.archived, fact.pinned))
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
    // It runs after every decision and answer, so it reads only the pending
    // requests' ids and settings.db; a request's own row is read only once a
    // decision is found on it. The pending-id read already leaves out every
    // answered request at the pin, so a head holding no answer edge is enough.
    let at = work.high_water().await?;
    let head = work.recipient_items_head_at(Vec::new(), at).await?;
    let ahead = DecisionsAhead::read(work, &head, settings).await?;
    if ahead.is_empty() {
        return Ok(FinishedDecisions::default());
    }
    let mut unfinished = Vec::new();
    for (id, decided) in ahead.by_question {
        let question = crate::decode(&work.storage.get_node_at(&work.scope, &id, at).await?)?;
        unfinished.push((question, decided.decision, decided.to));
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
    let n = hylla_settings::changes_counted(shown);
    format!("{n} {}", if n == 1 { "change" } else { "changes" })
}

/// How long `calls` asked a timed change to hold. The stored row holds only the
/// end, and the length a person reads must not be worked out by subtraction.
#[must_use]
pub fn asked_seconds(calls: &[SettingsCall]) -> Option<u64> {
    calls
        .iter()
        .rev()
        .find_map(|call| call.arguments.get("for_seconds")?.as_u64())
}

/// What a decided request's card says from then on, in place of the ask,
/// counting the changes as the request showed them.
#[must_use]
pub fn outcome_words(decided: &DecidedRequest, shown: &[ShownChange]) -> String {
    if hylla_settings::timed_ask_refused(decided, shown) {
        return hylla_settings::TIMED_ASK_ENDED.to_owned();
    }
    if decided.approved {
        format!("Approved: {} applied.", changes_count(shown))
    } else {
        "Denied: nothing changed.".to_owned()
    }
}
