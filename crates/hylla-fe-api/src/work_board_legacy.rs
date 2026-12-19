//! The board read node by node: one storage call per card, edge and thread
//! node. The oracle the batched read is held equal to; nothing outside the
//! tests reaches it.

use std::collections::BTreeMap;

use futures::TryStreamExt;
use hylla_model::{ArtifactRef, Edge, EdgeQuery, Node, NodeId, NodeQuery, Scope, Snapshot};
use hylla_settings::SettingsDb;
use hylla_storage::StorageError;
use hylla_work::{
    Author, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind, WorkNodeVersion,
};

use hylla_work::BoardOrder;

use super::{
    BoardEntry, CardThread, CommentShape, KanbanBoardError, WORK_ARTIFACT_ID, WORK_BRANCH,
    attachment_read_back, board_looks, corrupt, default_recipients, entry_kind, kanban_links,
    step_of_card, unescape, write_number,
};
use crate::dto::{
    KanbanAttachment, KanbanBoard, KanbanCard, KanbanColumn, KanbanEntry, KanbanFreeCard,
    KanbanQuestion, KanbanReceipt, KanbanRun,
};

/// The links the person reads: they see every target, which the batched
/// read asks of the one access check, and this oracle is held equal to it.
/// Each linked card's title is read alone.
async fn person_links(
    work: &WorkGraph,
    links: Vec<hylla_work::Link>,
) -> Result<Vec<crate::dto::KanbanLink>, WorkError> {
    let mut titles = BTreeMap::new();
    for link in &links {
        let hylla_work::LinkTarget::Card { id } = &link.target else {
            continue;
        };
        let title = match work.node(id).await {
            Ok(card) if card.kind == WorkNodeKind::Card => card.title,
            Ok(_) | Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => None,
            Err(other) => return Err(other),
        };
        titles.insert(id.clone(), title);
    }
    kanban_links(
        links,
        |_| Ok(true),
        |id| Ok(titles.get(id).cloned().flatten()),
    )
}

async fn head_rows(
    work: &WorkGraph,
    scope: &Scope,
    kind: WorkNodeKind,
) -> Result<Vec<Node>, KanbanBoardError> {
    Ok(work
        .storage()
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            kinds: vec![kind.as_str().into()],
            ..NodeQuery::default()
        })
        .try_collect()
        .await?)
}

async fn attachments(
    work: &WorkGraph,
    on: &NodeId,
) -> Result<Vec<KanbanAttachment>, KanbanBoardError> {
    let mut out = Vec::new();
    for node in work.attachments_of(on).await? {
        out.push(attachment_read_back(work, &node).await?);
    }
    Ok(out)
}

async fn entry(work: &WorkGraph, node: WorkNode) -> Result<KanbanEntry, KanbanBoardError> {
    let change = node
        .change
        .as_ref()
        .map(serde_json::to_value)
        .transpose()
        .map_err(|e| corrupt(&node.id, format!("board change: {e}")))?;
    let mut names = BTreeMap::new();
    if let Some(hylla_work::BoardChange::Reparented { from, to }) = &node.change {
        for id in from.iter().chain(to) {
            let name = match work.node(id).await {
                Ok(card) => hylla_work::quoted(card.title.as_deref().unwrap_or_default()),
                Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => {
                    hylla_work::REMOVED_CARD.to_owned()
                }
                Err(other) => return Err(other.into()),
            };
            names.insert(id.clone(), name);
        }
    }
    let body = node.words(|id| {
        names
            .get(id)
            .cloned()
            .ok_or_else(|| corrupt(&node.id, format!("names no card {id}")))
    })?;
    Ok(KanbanEntry {
        attachments: attachments(work, &node.id).await?,
        receipts: receipts(work, &node.id).await?,
        id: node.id.as_str().to_owned(),
        kind: entry_kind(&node).to_owned(),
        label: node.label,
        notify: node.notify,
        change,
        author: node.author.as_str().to_owned(),
        body,
        to: node.to,
        sent_at: node.sent_at,
        settings_decision: crate::work_board::settings_decision(node.settings_approval.as_ref()),
        links: person_links(work, node.links).await?,
    })
}

async fn receipts(work: &WorkGraph, item: &NodeId) -> Result<Vec<KanbanReceipt>, KanbanBoardError> {
    Ok(work
        .receipts_of(std::slice::from_ref(item))
        .await?
        .remove(item)
        .unwrap_or_default()
        .into_iter()
        .map(|r| KanbanReceipt {
            to: r.to,
            stage: r.stage.as_str().to_owned(),
            at: r.at,
        })
        .collect())
}

/// `item`'s own version and every file and receipt hung on it, node by node.
async fn own_touched(
    work: &WorkGraph,
    scope: &Scope,
    item: &NodeId,
    at: Snapshot,
) -> Result<Snapshot, KanbanBoardError> {
    let mut latest = at;
    for kind in [WorkEdgeKind::AttachedTo, WorkEdgeKind::ReceiptOf] {
        for source in incoming(work, scope, item, kind).await? {
            latest = latest.max(work.node_version(&source).await?.window.snapshot_start);
        }
    }
    Ok(latest)
}

/// The thread on `card`, the latest write to any entry of it, and the latest
/// write to any entry or anything hung on one.
async fn card_thread(
    work: &WorkGraph,
    scope: &Scope,
    card: &NodeId,
) -> Result<(CardThread, Option<Snapshot>, Option<Snapshot>), KanbanBoardError> {
    let mut thread = CardThread {
        comments: Vec::new(),
        history: Vec::new(),
        questions: Vec::new(),
        outcomes: Vec::new(),
        escalated: None,
    };
    let mut latest: Option<Snapshot> = None;
    let mut touched: Option<Snapshot> = None;
    for from in incoming(work, scope, card, WorkEdgeKind::On).await? {
        let read = work.node_version(&from).await?;
        latest = latest.max(Some(read.window.snapshot_start));
        touched = touched.max(Some(
            own_touched(work, scope, &from, read.window.snapshot_start).await?,
        ));
        let node = read.node;
        match node.kind {
            WorkNodeKind::Comment => {
                let shape = CommentShape::of(&node);
                thread.comment(shape, read.window.snapshot_start, entry(work, node).await?);
            }
            WorkNodeKind::Outcome => thread.outcomes.push(entry(work, node).await?),
            WorkNodeKind::Question => {
                let mut answers = Vec::new();
                let mut answered_at = None;
                for answer in incoming(work, scope, &node.id, WorkEdgeKind::Answers).await? {
                    let read = work.node_version(&answer).await?;
                    answered_at = Some(
                        answered_at.map_or(read.window.snapshot_start, |at: Snapshot| {
                            at.min(read.window.snapshot_start)
                        }),
                    );
                    latest = latest.max(Some(read.window.snapshot_start));
                    touched = touched.max(Some(
                        own_touched(work, scope, &answer, read.window.snapshot_start).await?,
                    ));
                    answers.push(entry(work, read.node).await?);
                }
                let caused_by = followed_up(work, &node.id).await?;
                let edges = work.edges_from(&node.id).await?;
                let causes: Vec<_> = edges
                    .iter()
                    .filter(|edge| edge.kind == WorkEdgeKind::CausedBy)
                    .collect();
                if causes.len() > 1 {
                    return Err(corrupt(&node.id, "question has more than one cause"));
                }
                let automatic = causes.first().is_some_and(|edge| edge.to == *card);
                if automatic
                    && !edges
                        .iter()
                        .any(|edge| edge.kind == WorkEdgeKind::On && edge.to == *card)
                {
                    return Err(corrupt(
                        &node.id,
                        "automatic question is not on its causing card",
                    ));
                }
                let (title, body) = if automatic {
                    let current = match answered_at {
                        Some(at) => {
                            let before = at
                                .value()
                                .checked_sub(1)
                                .filter(|value| *value >= 0)
                                .ok_or_else(|| {
                                    corrupt(&node.id, "answer has no preceding snapshot")
                                })?;
                            work.head_at(Snapshot::new(before)).await?.node(card)?
                        }
                        None => work.node(card).await?,
                    };
                    let (title, body) =
                        hylla_work::card_question_text(current.title.as_deref(), &current.body)?;
                    (Some(title), body)
                } else {
                    (node.title, node.body)
                };
                thread.questions.push(KanbanQuestion {
                    error: None,
                    settings_request: crate::work_board::settings_request(
                        node.settings_approval.as_ref(),
                    ),
                    attachments: attachments(work, &node.id).await?,
                    receipts: receipts(work, &node.id).await?,
                    id: node.id.as_str().to_owned(),
                    author: node.author.as_str().to_owned(),
                    title,
                    body,
                    label: node.label,
                    notify: node.notify,
                    caused_by,
                    raised_by_card: automatic,
                    answers,
                    to: node.to,
                    sent_at: node.sent_at,
                    links: person_links(work, node.links).await?,
                });
            }
            other => return Err(corrupt(&node.id, format!("{other:?} node is `on` a card"))),
        }
    }
    Ok((thread, latest, touched))
}

async fn followed_up(
    work: &WorkGraph,
    question: &NodeId,
) -> Result<Option<String>, KanbanBoardError> {
    let mut prior = None;
    for edge in work.edges_from(question).await? {
        if edge.kind != WorkEdgeKind::CausedBy
            || work.node(&edge.to).await?.kind != WorkNodeKind::Question
        {
            continue;
        }
        if prior.replace(edge.to.as_str().to_owned()).is_some() {
            return Err(corrupt(
                question,
                "question follows up more than one question",
            ));
        }
    }
    Ok(prior)
}

async fn incoming(
    work: &WorkGraph,
    scope: &Scope,
    to: &NodeId,
    kind: WorkEdgeKind,
) -> Result<Vec<NodeId>, KanbanBoardError> {
    let edges: Vec<Edge> = work
        .storage()
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            to: Some(to.clone()),
            ..EdgeQuery::default()
        })
        .try_filter(|e| std::future::ready(e.relation_kind.as_deref() == Some(kind.as_str())))
        .try_collect()
        .await?;
    // The batched read's order, earliest written first, so a card's thread and
    // its history read in the same order on both.
    Ok(hylla_work::added_order(edges.iter()))
}

async fn board_entry(
    work: &WorkGraph,
    scope: &Scope,
    row: &Node,
    runs: &BTreeMap<NodeId, (String, KanbanRun)>,
    created: &BTreeMap<NodeId, WorkNodeVersion>,
    order: &BoardOrder,
) -> Result<Option<BoardEntry>, KanbanBoardError> {
    let err = match read_board_entry(work, scope, row, runs, created, order).await {
        Ok(entry) => return Ok(entry),
        Err(err) => err,
    };
    let vanished = matches!(
        err,
        KanbanBoardError::Work(WorkError::Storage(StorageError::NodeNotFound { .. }))
            | KanbanBoardError::Storage(StorageError::NodeNotFound { .. })
    );
    if !vanished {
        return Err(err);
    }
    match work.node(&row.core.id).await {
        Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => Ok(None),
        Ok(_) => Err(err),
        Err(other) => Err(other.into()),
    }
}

async fn read_board_entry(
    work: &WorkGraph,
    scope: &Scope,
    row: &Node,
    runs: &BTreeMap<NodeId, (String, KanbanRun)>,
    created: &BTreeMap<NodeId, WorkNodeVersion>,
    order: &BoardOrder,
) -> Result<Option<BoardEntry>, KanbanBoardError> {
    let id = row.core.id.clone();
    let current = work.node_version(&id).await?;
    let card = current.node;
    let card_at = current.window.snapshot_start;
    let origin = created
        .get(&id)
        .ok_or_else(|| corrupt(&id, "card at HEAD has no first version"))?;
    let author = card
        .effective_maker(&origin.node.author)
        .as_str()
        .to_owned();
    let created_at = origin.window.snapshot_start;
    let card_touched = own_touched(work, scope, &id, card_at).await?;
    let seqs = |latest: Option<Snapshot>, touched: Option<Snapshot>| {
        (
            write_number(latest.map_or(card_at, |t| t.max(card_at))),
            write_number(touched.map_or(card_touched, |t| t.max(card_touched))),
        )
    };
    let edges = work.edges_from(&id).await?;
    let step_of = edges
        .iter()
        .find(|e| e.kind == WorkEdgeKind::StepOf)
        .map(|e| e.to.clone());
    let parent = edges
        .iter()
        .find(|e| e.kind == WorkEdgeKind::ChildOf)
        .map(|e| e.to.as_str().to_owned());
    let run_node = match (step_of, card.column) {
        (Some(run_node), None) => run_node,
        (None, Some(column)) => {
            let title = card
                .title
                .ok_or_else(|| corrupt(&id, "card tied to no run carries no title"))?;
            let (thread, latest, touched) = card_thread(work, scope, &id).await?;
            let (updated_seq, touched_seq) = seqs(latest, touched);
            let archived = card.archived;
            let free = KanbanFreeCard {
                touched_seq,
                thread_held: true,
                links: person_links(work, card.links).await?,
                parent,
                position: if archived {
                    None
                } else {
                    order.position(&column, &id)
                },
                pinned: card.pinned,
                kind: card.card_kind,
                colour: card.colour,
                archived,
                attachments: attachments(work, &id).await?,
                receipts: receipts(work, &id).await?,
                writers: thread.writers(&author),
                to: card.to.clone(),
                sent_at: origin.node.sent_at.clone(),
                id: id.as_str().to_owned(),
                title,
                column,
                branch: card.branch,
                body: card.body,
                version: card.uuid.to_string(),
                author,
                created_seq: write_number(created_at),
                topped_seq: thread.topped(created_at),
                updated_seq,
                comments: thread.comments,
                history: thread.history,
                questions: thread.questions,
                outcomes: thread.outcomes,
            };
            return Ok(Some(if archived {
                BoardEntry::Archived(free)
            } else {
                BoardEntry::Free(free)
            }));
        }
        (Some(_), Some(_)) => {
            return Err(corrupt(
                &id,
                "card is a run step and carries its own column",
            ));
        }
        (None, None) => {
            return Err(corrupt(
                &id,
                "card carries neither a step_of edge nor a column of its own",
            ));
        }
    };
    let column = card.body;
    let (run_key, run) = runs
        .get(&run_node)
        .ok_or_else(|| corrupt(&id, format!("step_of names {run_node}, not a run at HEAD")))?;
    let step_key = step_of_card(&id, row.core.name.as_str(), run_key)?;
    let (thread, latest, touched) = card_thread(work, scope, &id).await?;
    let (updated_seq, touched_seq) = seqs(latest, touched);
    Ok(Some(BoardEntry::Run(KanbanCard {
        touched_seq,
        thread_held: true,
        writers: thread.writers(&author),
        attachments: attachments(work, &id).await?,
        position: order.position(&column, &id),
        id: id.as_str().to_owned(),
        run_id: run.run_id.clone(),
        step_key,
        column,
        author,
        created_seq: write_number(created_at),
        topped_seq: thread.topped(created_at),
        updated_seq,
        comments: thread.comments,
        history: thread.history,
        questions: thread.questions,
        outcomes: thread.outcomes,
    })))
}

/// The board, read node by node.
pub(super) async fn kanban_board(
    work: &WorkGraph,
    settings: &SettingsDb,
    sessions: Option<&std::path::Path>,
    person: Option<&Author>,
) -> Result<KanbanBoard, KanbanBoardError> {
    let order = hylla_work::board_order(work).await?;
    let columns = settings
        .vocab_column_list(None)
        .await?
        .items
        .into_iter()
        .map(|c| KanbanColumn {
            order: order
                .columns
                .get(&c.name)
                .map(|ids| ids.iter().map(|id| id.as_str().to_owned()).collect())
                .unwrap_or_default(),
            name: c.name,
            label: c.label,
            position: c.position,
            hidden: c.hidden,
            private: c.private,
            colour: c.colour,
        })
        .collect();

    let scope = Scope::Artifact(ArtifactRef::new(WORK_ARTIFACT_ID, WORK_BRANCH)?);

    let mut runs: BTreeMap<NodeId, (String, KanbanRun)> = BTreeMap::new();
    for row in head_rows(work, &scope, WorkNodeKind::Run).await? {
        let id = row.core.id.clone();
        let key = row.core.name.to_string();
        let run = KanbanRun {
            id: id.as_str().to_owned(),
            run_id: unescape(&id, &key)?,
            workflow: work.node(&id).await?.body,
        };
        runs.insert(id, (key, run));
    }

    let mut cards = Vec::new();
    let mut free_cards = Vec::new();
    let mut archived_cards = Vec::new();
    let looks = board_looks(settings).await?;
    let listed = head_rows(work, &scope, WorkNodeKind::Card).await?;
    let created = work.first_versions(WorkNodeKind::Card).await?;
    for row in listed {
        match board_entry(work, &scope, &row, &runs, &created, &order).await? {
            Some(BoardEntry::Run(card)) => cards.push(card),
            Some(BoardEntry::Free(card)) => free_cards.push(card),
            Some(BoardEntry::Archived(card)) => archived_cards.push(card),
            None => {}
        }
    }
    let archived_count = archived_cards.len();
    if !looks.archived_lane_shown {
        archived_cards.clear();
    }
    cards.sort_by(|a, b| (&a.run_id, &a.step_key).cmp(&(&b.run_id, &b.step_key)));
    archived_cards.sort_by_key(|card: &KanbanFreeCard| {
        order.archived.iter().position(|id| id.as_str() == card.id)
    });

    let mut runs: Vec<KanbanRun> = runs.into_values().map(|(_, run)| run).collect();
    runs.sort_by(|a, b| a.run_id.cmp(&b.run_id));
    free_cards.sort_by(|a, b| a.id.cmp(&b.id));
    let people = super::board_people(settings, sessions).await?;
    Ok(KanbanBoard {
        columns,
        runs,
        cards,
        free_cards,
        person: person.map(|p| p.as_str().to_owned()),
        recipients_default: default_recipients(settings).await?,
        participants: people.participants,
        sessions: people.sessions,
        aliases: people.aliases,
        archived_cards,
        archived_count,
        archived_lane_shown: looks.archived_lane_shown,
        sub_cards_separate: looks.sub_cards_separate,
        card_kinds: looks.card_kinds,
        entry_labels: looks.entry_labels,
        colours: looks.colours,
    })
}
