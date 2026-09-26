//! The kanban board as a read of the work graph (DL-336) with columns from the
//! declared vocabulary (DL-312).
//!
//! Nothing here names a column: the declaration supplies them in order, and a
//! card whose column the declaration lacks is returned as-is so the viewer can
//! fail loud on it instead of the read hiding it.

use std::collections::BTreeMap;

use futures::TryStreamExt;
use hylla_model::{ArtifactRef, EdgeQuery, ModelError, Node, NodeId, NodeQuery, Scope};
use hylla_settings::{SettingsDb, SettingsError};
use hylla_storage::StorageError;
use hylla_work::{WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind};

use crate::dto::{
    KanbanBoard, KanbanCard, KanbanColumn, KanbanEntry, KanbanFreeCard, KanbanQuestion, KanbanRun,
};

/// The scope `hylla-work` writes every node under. Restated because the crate
/// keeps it private; a mismatch reads as an empty board, which the named test
/// seeding through `WorkGraph::create` refutes.
const WORK_ARTIFACT_ID: &str = "hylla.work";
const WORK_BRANCH: &str = "main";

/// Why the board could not be read. Every refusal names the row it refused.
#[derive(Debug, thiserror::Error)]
pub enum KanbanBoardError {
    /// A work row does not have the shape the runtime projection writes.
    #[error("work row {id} is not a well-formed board row: {reason}")]
    Corrupt {
        /// Offending row.
        id: String,
        /// What was wrong.
        reason: String,
    },
    /// Reading the declared column vocabulary failed.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// Work-graph failure.
    #[error(transparent)]
    Work(#[from] WorkError),
    /// Storage failure.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// Scope construction failure.
    #[error(transparent)]
    Model(#[from] ModelError),
}

fn corrupt(id: &NodeId, reason: impl Into<String>) -> KanbanBoardError {
    KanbanBoardError::Corrupt {
        id: id.as_str().to_owned(),
        reason: reason.into(),
    }
}

/// Inverse of the projection's key escaping. An escape it did not write is
/// corruption, never passed through.
fn unescape(id: &NodeId, raw: &str) -> Result<String, KanbanBoardError> {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        let code = rest.get(at + 1..at + 3);
        out.push(match code {
            Some("25") => '%',
            Some("2F") => '/',
            Some("3A") => ':',
            _ => return Err(corrupt(id, format!("unknown escape in key {raw:?}"))),
        });
        rest = &rest[at + 3..];
    }
    out.push_str(rest);
    Ok(out)
}

async fn head_rows(
    work: &WorkGraph,
    scope: &Scope,
    kind: WorkNodeKind,
) -> Result<Vec<Node>, KanbanBoardError> {
    // No snapshot predicate: HEAD, so only each card's open window, which is its
    // current column.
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

/// Everything hanging on a card: its comments, questions with their answers, and outcomes.
struct CardThread {
    comments: Vec<KanbanEntry>,
    questions: Vec<KanbanQuestion>,
    outcomes: Vec<KanbanEntry>,
}

fn entry(node: WorkNode) -> KanbanEntry {
    KanbanEntry {
        id: node.id.as_str().to_owned(),
        author: node.author.as_str().to_owned(),
        body: node.body,
    }
}

async fn card_thread(
    work: &WorkGraph,
    scope: &Scope,
    card: &NodeId,
) -> Result<CardThread, KanbanBoardError> {
    let mut thread = CardThread {
        comments: Vec::new(),
        questions: Vec::new(),
        outcomes: Vec::new(),
    };
    for from in incoming(work, scope, card, WorkEdgeKind::On).await? {
        let node = work.node(&from).await?;
        match node.kind {
            WorkNodeKind::Comment => thread.comments.push(entry(node)),
            WorkNodeKind::Outcome => thread.outcomes.push(entry(node)),
            WorkNodeKind::Question => {
                let mut answers = Vec::new();
                for answer in incoming(work, scope, &node.id, WorkEdgeKind::Answers).await? {
                    answers.push(entry(work.node(&answer).await?));
                }
                let caused_by = followed_up(work, &node.id).await?;
                thread.questions.push(KanbanQuestion {
                    id: node.id.as_str().to_owned(),
                    author: node.author.as_str().to_owned(),
                    title: node.title,
                    body: node.body,
                    caused_by,
                    answers,
                });
            }
            // The work graph admits `on` only from the three kinds above.
            other => return Err(corrupt(&node.id, format!("{other:?} node is `on` a card"))),
        }
    }
    Ok(thread)
}

/// The question `question` follows up. `caused_by` admits any target, so only
/// a question target makes a follow-up; two would leave the viewer unable to
/// say which one it replies to.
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

/// Sources of `kind` edges into `to`, in id order so a card reads the same on every poll.
async fn incoming(
    work: &WorkGraph,
    scope: &Scope,
    to: &NodeId,
    kind: WorkEdgeKind,
) -> Result<Vec<NodeId>, KanbanBoardError> {
    let mut from: Vec<NodeId> = work
        .storage()
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            to: Some(to.clone()),
            ..EdgeQuery::default()
        })
        .try_filter(|e| std::future::ready(e.relation_kind.as_deref() == Some(kind.as_str())))
        .map_ok(|e| e.from)
        .try_collect()
        .await?;
    from.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    Ok(from)
}

/// The step a card projects, read off its key under its run's key.
fn step_of_card(card: &NodeId, key: &str, run_key: &str) -> Result<String, KanbanBoardError> {
    let step = key
        .strip_prefix(run_key)
        .and_then(|s| s.strip_prefix(':'))
        .ok_or_else(|| {
            corrupt(
                card,
                format!("key {key:?} is not under run key {run_key:?}"),
            )
        })?;
    unescape(card, step)
}

/// `(run_id, step_key)` of the step `card` projects, read the way the board
/// reads it so an answer resumes exactly the step the board shows.
///
/// # Errors
/// A card with no run, a key the projection did not write, or storage failure.
#[cfg(feature = "card-answer")]
pub(crate) async fn card_run_step(
    work: &WorkGraph,
    card: &NodeId,
) -> Result<(String, String), KanbanBoardError> {
    let scope = Scope::Artifact(ArtifactRef::new(WORK_ARTIFACT_ID, WORK_BRANCH)?);
    let run_node = work
        .edges_from(card)
        .await?
        .into_iter()
        .find(|e| e.kind == WorkEdgeKind::StepOf)
        .map(|e| e.to)
        .ok_or_else(|| corrupt(card, "card carries no step_of edge"))?;
    let run_key = work
        .storage()
        .get_node(&scope, &run_node)
        .await?
        .core
        .name
        .to_string();
    let card_key = work.storage().get_node(&scope, card).await?.core.name;
    Ok((
        unescape(&run_node, &run_key)?,
        step_of_card(card, card_key.as_str(), &run_key)?,
    ))
}

/// The board DTO: declared columns in declared order, every run and card at
/// HEAD. Fully drained; nothing is capped.
///
/// # Errors
/// A settings or storage failure, or a card with neither a run nor a column of
/// its own, a key the projection did not write, or a run key disagreeing with
/// its card's key.
pub async fn kanban_board(
    work: &WorkGraph,
    settings: &SettingsDb,
) -> Result<KanbanBoard, KanbanBoardError> {
    let columns = settings
        .vocab_column_list(None)
        .await?
        .items
        .into_iter()
        .map(|c| KanbanColumn {
            name: c.name,
            position: c.position,
        })
        .collect();

    let scope = Scope::Artifact(ArtifactRef::new(WORK_ARTIFACT_ID, WORK_BRANCH)?);

    // node id → (escaped key, run DTO)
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
    for row in head_rows(work, &scope, WorkNodeKind::Card).await? {
        let id = row.core.id.clone();
        let card = work.node(&id).await?;
        let step_of = work
            .edges_from(&id)
            .await?
            .into_iter()
            .find(|e| e.kind == WorkEdgeKind::StepOf)
            .map(|e| e.to);
        // A run's card keeps its column in its body; a card tied to no run
        // carries a column field, and one with neither has no place on the board.
        let run_node = match (step_of, card.column) {
            (Some(run_node), None) => run_node,
            // Archived means off the board; the card and its thread stay stored.
            (None, Some(_)) if card.archived => continue,
            (None, Some(column)) => {
                let title = card
                    .title
                    .ok_or_else(|| corrupt(&id, "card tied to no run carries no title"))?;
                let thread = card_thread(work, &scope, &id).await?;
                free_cards.push(KanbanFreeCard {
                    id: id.as_str().to_owned(),
                    title,
                    column,
                    branch: card.branch,
                    body: card.body,
                    comments: thread.comments,
                    questions: thread.questions,
                    outcomes: thread.outcomes,
                });
                continue;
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
        let thread = card_thread(work, &scope, &id).await?;
        cards.push(KanbanCard {
            id: id.as_str().to_owned(),
            run_id: run.run_id.clone(),
            step_key,
            column,
            comments: thread.comments,
            questions: thread.questions,
            outcomes: thread.outcomes,
        });
    }
    cards.sort_by(|a, b| (&a.run_id, &a.step_key).cmp(&(&b.run_id, &b.step_key)));

    let mut runs: Vec<KanbanRun> = runs.into_values().map(|(_, run)| run).collect();
    runs.sort_by(|a, b| a.run_id.cmp(&b.run_id));
    free_cards.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(KanbanBoard {
        columns,
        runs,
        cards,
        free_cards,
    })
}

#[cfg(test)]
mod tests {
    use hylla_storage_libsql::LibsqlStorage;
    use hylla_work::{Author, NewWorkNode};
    use pretty_assertions::assert_eq;

    use super::*;

    async fn work() -> WorkGraph {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        WorkGraph::from_storage(std::sync::Arc::new(storage))
            .await
            .expect("schema")
    }

    fn node(kind: WorkNodeKind, key: &str, body: &str) -> NewWorkNode {
        NewWorkNode {
            kind,
            key: key.to_owned(),
            author: Author::new("board-test").expect("author"),
            body: body.to_owned(),
        }
    }

    /// THE NAMED TEST: a declared column no compiled list ever named reaches the
    /// DTO in declared order, holding both of its cards.
    #[tokio::test]
    async fn board_lists_declared_column_in_declared_order_with_its_cards() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        // Declared out of name order, and after the shipped seed columns, so
        // position, not name or insertion, must decide.
        settings
            .vocab_column_declare("shipped", 1030)
            .await
            .unwrap();
        settings.vocab_column_declare("triage", 1010).await.unwrap();
        settings.vocab_column_declare("intake", 1000).await.unwrap();

        let work = work().await;
        let run = work
            .create(node(WorkNodeKind::Run, "run%2F1", "wf-board"), &[])
            .await
            .expect("run");
        for step in ["alpha", "beta%3Ab"] {
            work.create(
                node(WorkNodeKind::Card, &format!("run%2F1:{step}"), "triage"),
                &[(WorkEdgeKind::StepOf, run.id.clone())],
            )
            .await
            .expect("card");
        }
        let alpha = work.id_for(WorkNodeKind::Card, "run%2F1:alpha").unwrap();
        work.create(
            node(WorkNodeKind::Comment, "c1", "looks fine"),
            &[(WorkEdgeKind::On, alpha.clone())],
        )
        .await
        .unwrap();
        let q = work
            .create(
                node(WorkNodeKind::Question, "q1", "why?"),
                &[(WorkEdgeKind::On, alpha.clone())],
            )
            .await
            .unwrap();
        work.create(
            node(WorkNodeKind::Question, "q2", "and?"),
            &[(WorkEdgeKind::On, alpha.clone())],
        )
        .await
        .unwrap();
        let a1 = work
            .create(
                node(WorkNodeKind::Answer, "a1", "because"),
                &[(WorkEdgeKind::Answers, q.id.clone())],
            )
            .await
            .unwrap();
        let outcome = work
            .create(
                node(WorkNodeKind::Outcome, "o1", "drafted"),
                &[(WorkEdgeKind::On, alpha.clone())],
            )
            .await
            .unwrap();

        let board = kanban_board(&work, &settings).await.expect("board");

        let names: Vec<&str> = board.columns.iter().map(|c| c.name.as_str()).collect();
        assert!(
            names.ends_with(&["intake", "triage", "shipped"]),
            "declared order: {names:?}"
        );
        assert_eq!(
            board.runs,
            [KanbanRun {
                id: run.id.as_str().to_owned(),
                run_id: "run/1".into(),
                workflow: "wf-board".into(),
            }]
        );
        let in_triage: Vec<(&str, &str, usize, usize)> = board
            .cards
            .iter()
            .filter(|c| c.column == "triage")
            .map(|c| {
                (
                    c.run_id.as_str(),
                    c.step_key.as_str(),
                    c.comments.len(),
                    c.questions.len(),
                )
            })
            .collect();
        assert_eq!(
            in_triage,
            [("run/1", "alpha", 1, 2), ("run/1", "beta:b", 0, 0)]
        );

        let entry = |id: &NodeId, body: &str| KanbanEntry {
            id: id.as_str().to_owned(),
            author: "board-test".into(),
            body: body.into(),
        };
        let question = |id: &NodeId, body: &str, answers: Vec<KanbanEntry>| KanbanQuestion {
            id: id.as_str().to_owned(),
            author: "board-test".into(),
            title: None,
            body: body.into(),
            caused_by: None,
            answers,
        };
        let alpha_card = &board.cards[0];
        let comment = work.id_for(WorkNodeKind::Comment, "c1").unwrap();
        let q2 = work.id_for(WorkNodeKind::Question, "q2").unwrap();
        assert_eq!(alpha_card.comments, [entry(&comment, "looks fine")]);
        assert_eq!(
            alpha_card.questions,
            [
                question(&q.id, "why?", vec![entry(&a1.id, "because")]),
                question(&q2, "and?", Vec::new()),
            ],
            "every question with the answers that settle it, open ones included, in id order"
        );
        assert_eq!(alpha_card.outcomes, [entry(&outcome.id, "drafted")]);
    }

    /// A card column absent from the declaration is returned, never dropped.
    #[tokio::test]
    async fn undeclared_card_column_is_returned_not_dropped() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings.vocab_column_declare("intake", 0).await.unwrap();
        let work = work().await;
        let run = work
            .create(node(WorkNodeKind::Run, "r", "wf"), &[])
            .await
            .unwrap();
        work.create(
            node(WorkNodeKind::Card, "r:s", "limbo"),
            &[(WorkEdgeKind::StepOf, run.id.clone())],
        )
        .await
        .unwrap();
        let board = kanban_board(&work, &settings).await.expect("board");
        assert_eq!(board.cards.len(), 1);
        assert_eq!(board.cards[0].column, "limbo");
    }

    /// A card with no run is refused by id, never shown orphaned.
    #[tokio::test]
    async fn card_without_run_is_refused_by_id() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let work = work().await;
        let card = work
            .create(node(WorkNodeKind::Card, "r:s", "intake"), &[])
            .await
            .unwrap();
        let err = kanban_board(&work, &settings)
            .await
            .expect_err("orphan card refused");
        assert!(
            matches!(&err, KanbanBoardError::Corrupt { id, .. } if id == card.id.as_str()),
            "{err:?}"
        );
    }

    /// A card tied to no run reads beside run cards, with its own column,
    /// title, branch and thread; it never fails the board.
    #[tokio::test]
    async fn free_standing_card_is_listed_beside_run_cards() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let work = work().await;
        let run = work
            .create(node(WorkNodeKind::Run, "r", "wf"), &[])
            .await
            .unwrap();
        work.create(
            node(WorkNodeKind::Card, "r:s", "intake"),
            &[(WorkEdgeKind::StepOf, run.id.clone())],
        )
        .await
        .unwrap();
        let cols = hylla_work::DeclaredColumns::new(["todo", "doing"]).unwrap();
        let author = || Author::new("orch").unwrap();
        let free = work
            .create_card(
                hylla_work::NewCard {
                    key: "ka".into(),
                    author: author(),
                    title: "K-a".into(),
                    column: "todo".into(),
                    body: "free text".into(),
                },
                &cols,
            )
            .await
            .unwrap();
        let free = work
            .move_card(&free, author(), "doing", &cols)
            .await
            .unwrap();
        work.link_branch(&free, author(), "work/ka").await.unwrap();
        let q = work
            .create(
                node(WorkNodeKind::Question, "q", "which?"),
                &[(WorkEdgeKind::On, free.id.clone())],
            )
            .await
            .unwrap();
        let a = work.answer(&q, author(), "this").await.unwrap();

        let board = kanban_board(&work, &settings).await.expect("board");

        assert_eq!(board.cards.len(), 1);
        assert_eq!(board.cards[0].column, "intake");
        assert_eq!(
            board.free_cards,
            [KanbanFreeCard {
                id: free.id.as_str().to_owned(),
                title: "K-a".into(),
                column: "doing".into(),
                branch: Some("work/ka".into()),
                body: "free text".into(),
                comments: Vec::new(),
                questions: vec![KanbanQuestion {
                    id: q.id.as_str().to_owned(),
                    author: "board-test".into(),
                    title: None,
                    body: "which?".into(),
                    caused_by: None,
                    answers: vec![KanbanEntry {
                        id: a.id.as_str().to_owned(),
                        author: "orch".into(),
                        body: "this".into(),
                    }],
                }],
                outcomes: Vec::new(),
            }]
        );
    }

    /// An archived card leaves the desktop board; unarchived, it returns.
    #[tokio::test]
    async fn an_archived_card_is_off_the_board_until_unarchived() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let work = work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
        let author = || Author::new("orch").unwrap();
        let card = work
            .create_card(
                hylla_work::NewCard {
                    key: "old".into(),
                    author: author(),
                    title: "Old".into(),
                    column: "todo".into(),
                    body: "done with".into(),
                },
                &cols,
            )
            .await
            .unwrap();
        let archived = work.archive_card(&card, author()).await.unwrap();
        let board = kanban_board(&work, &settings).await.expect("board");
        assert!(board.free_cards.is_empty(), "{:?}", board.free_cards);

        work.unarchive_card(&archived, author()).await.unwrap();
        let board = kanban_board(&work, &settings).await.expect("board");
        assert_eq!(board.free_cards.len(), 1);
    }

    /// A follow-up names the question it replies to; a `caused_by` edge to
    /// anything but a question makes no follow-up.
    #[tokio::test]
    async fn follow_up_question_names_the_question_it_follows() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let work = work().await;
        let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
        let card = work
            .create_card(
                hylla_work::NewCard {
                    key: "k".into(),
                    author: Author::new("orch").unwrap(),
                    title: "K".into(),
                    column: "todo".into(),
                    body: String::new(),
                },
                &cols,
            )
            .await
            .unwrap();
        let on = (WorkEdgeKind::On, card.id.clone());
        let first = work
            .create(
                node(WorkNodeKind::Question, "q1", "which?"),
                std::slice::from_ref(&on),
            )
            .await
            .unwrap();
        let note = work
            .create(
                node(WorkNodeKind::Comment, "c", "fyi"),
                std::slice::from_ref(&on),
            )
            .await
            .unwrap();
        let follow = work
            .create(
                node(WorkNodeKind::Question, "q2", "and then?"),
                &[on.clone(), (WorkEdgeKind::CausedBy, first.id.clone())],
            )
            .await
            .unwrap();
        let prompted = work
            .create(
                node(WorkNodeKind::Question, "q3", "prompted by a comment"),
                &[on, (WorkEdgeKind::CausedBy, note.id.clone())],
            )
            .await
            .unwrap();

        let board = kanban_board(&work, &settings).await.expect("board");

        let links: Vec<(&str, Option<&str>)> = board.free_cards[0]
            .questions
            .iter()
            .map(|q| (q.id.as_str(), q.caused_by.as_deref()))
            .collect();
        assert_eq!(
            links,
            [
                (first.id.as_str(), None),
                (follow.id.as_str(), Some(first.id.as_str())),
                (prompted.id.as_str(), None),
            ]
        );
    }

    #[test]
    fn unescape_inverts_the_projection_escape_and_refuses_unknown() {
        let id = crate::parse_node_id("hylla.work@main/card/x").expect("id");
        assert_eq!(unescape(&id, "a%252Fb%2Fc%3Ad").unwrap(), "a%2Fb/c:d");
        assert!(unescape(&id, "a%zz").is_err());
        assert!(unescape(&id, "a%2").is_err());
    }
}
