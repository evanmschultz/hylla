//! `--seed-board <path>`: writes the board cards and questions a DECLARED file
//! names into the work graph, through the same `WorkGraph` calls the card tools
//! make, so the browser tier has a card tied to no run with questions to answer.
//!
//! Test-only by construction: the questions stand in for what an agent would
//! ask, which is why the file carries an `honesty` field read back into the log.
//! A follow-up is a question with a `caused_by` edge to the question it replies
//! to, declared by that question's key.

use std::collections::BTreeMap;

use camino::Utf8PathBuf;
use hylla_fe_api::{
    Author, DeclaredColumns, NewCard, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind,
};
use hylla_model::NodeId;
use hylla_settings::SettingsDb;
use serde::Deserialize;

use crate::BoxError;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct QuestionDecl {
    key: String,
    body: String,
    #[serde(default)]
    follows_up: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CardDecl {
    key: String,
    title: String,
    column: String,
    body: String,
    questions: Vec<QuestionDecl>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BoardSeedDecl {
    author: String,
    honesty: String,
    cards: Vec<CardDecl>,
}

/// Reads `--seed-board <path>`. Absent = no board seeding; no value is a usage error.
pub(crate) fn seed_board_arg() -> Result<Option<Utf8PathBuf>, BoxError> {
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if arg == "--seed-board" {
            let value = args.next().ok_or(
                "--seed-board requires a path argument, e.g. --seed-board \
                 fixtures/e2e-seed-board.json",
            )?;
            return Ok(Some(Utf8PathBuf::from(value)));
        }
    }
    Ok(None)
}

/// Refuses a follow-up naming a key not declared EARLIER on the same card, so
/// no edge points at nothing. Checked before any write.
fn check_follow_ups(decl: &BoardSeedDecl) -> Result<(), BoxError> {
    for card in &decl.cards {
        let mut seen = Vec::new();
        for question in &card.questions {
            if let Some(prior) = &question.follows_up
                && !seen.contains(&prior)
            {
                return Err(format!(
                    "--seed-board question {:?} follows up {prior:?}, which is not declared \
                     before it on card {:?}",
                    question.key, card.key
                )
                .into());
            }
            seen.push(&question.key);
        }
    }
    Ok(())
}

/// Writes every declared card and its questions.
pub(crate) async fn seed_board(
    work: &WorkGraph,
    settings: &SettingsDb,
    path: &Utf8PathBuf,
) -> Result<(), BoxError> {
    let bytes = std::fs::read(path.as_std_path())
        .map_err(|e| format!("--seed-board cannot read {path}: {e}"))?;
    let decl: BoardSeedDecl = serde_json::from_slice(&bytes)
        .map_err(|e| format!("--seed-board cannot decode {path}: {e}"))?;
    check_follow_ups(&decl)?;
    let columns = DeclaredColumns::new(
        settings
            .vocab_column_list(None)
            .await?
            .items
            .into_iter()
            .map(|c| c.name),
    )?;
    let author = Author::new(decl.author)?;

    for card in decl.cards {
        let made = work
            .create_card(
                NewCard {
                    key: card.key,
                    author: author.clone(),
                    title: card.title,
                    column: card.column,
                    body: card.body,
                },
                &columns,
            )
            .await?;
        let mut asked: BTreeMap<String, NodeId> = BTreeMap::new();
        for question in card.questions {
            let mut links = vec![(WorkEdgeKind::On, made.id.clone())];
            if let Some(prior) = question.follows_up.as_ref().and_then(|k| asked.get(k)) {
                links.push((WorkEdgeKind::CausedBy, prior.clone()));
            }
            let node = work
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Question,
                        key: question.key.clone(),
                        author: author.clone(),
                        body: question.body,
                    },
                    &links,
                )
                .await?;
            asked.insert(question.key, node.id);
        }
        tracing::info!(card = %made.id, questions = asked.len(), "seeded board card");
    }
    tracing::info!(honesty = %decl.honesty, "board seed landed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_storage_libsql::LibsqlStorage;

    use super::*;

    async fn stores() -> (WorkGraph, SettingsDb) {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        let work = WorkGraph::from_storage(Arc::new(storage))
            .await
            .expect("schema");
        (work, SettingsDb::open_in_memory().await.expect("settings"))
    }

    fn write_decl(body: &str) -> Utf8PathBuf {
        let dir = Utf8PathBuf::from_path_buf(tempfile::tempdir().expect("tempdir").keep())
            .expect("utf8 tempdir");
        let path = dir.join("board.json");
        std::fs::write(path.as_std_path(), body).expect("write decl");
        path
    }

    /// The committed fixture seeds, per viewport, a board card with a follow-up
    /// the board reads back linked to its original, a card holding one long
    /// question, and a card to delete with no thread.
    #[tokio::test]
    async fn the_shipped_fixture_reads_back_as_board_cards_with_a_follow_up() {
        let (work, settings) = stores().await;
        let fixture = Utf8PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/e2e-seed-board.json"
        ));
        seed_board(&work, &settings, &fixture).await.expect("seed");

        let board = hylla_fe_api::work_board::kanban_board(&work, &settings)
            .await
            .expect("board");
        assert_eq!(board.free_cards.len(), 9, "{:?}", board.free_cards);
        let with_prefix = |prefix: &str| -> Vec<_> {
            board
                .free_cards
                .iter()
                .filter(|c| c.id.contains(prefix))
                .collect()
        };
        let (long, delete, linked) = (
            with_prefix("/e2e-long-"),
            with_prefix("/e2e-delete-"),
            with_prefix("/e2e-board-"),
        );
        assert_eq!((long.len(), delete.len(), linked.len()), (3, 3, 3));
        for card in long {
            let [only] = card.questions.as_slice() else {
                panic!("one question per long card: {:?}", card.questions);
            };
            assert!(only.body.lines().count() > 40, "{}", only.body);
        }
        for card in delete {
            assert!(card.questions.is_empty(), "{card:?}");
        }
        for card in linked {
            let [first, follow] = card.questions.as_slice() else {
                panic!("two questions per card: {:?}", card.questions);
            };
            assert_eq!(first.caused_by, None);
            assert_eq!(follow.caused_by.as_deref(), Some(first.id.as_str()));
            assert!(first.answers.is_empty() && follow.answers.is_empty());
        }
    }

    #[tokio::test]
    async fn a_follow_up_naming_an_undeclared_question_refuses() {
        let (work, settings) = stores().await;
        let path = write_decl(
            r#"{"author": "seed", "honesty": "test", "cards": [{
                "key": "c", "title": "T", "column": "backlog", "body": "",
                "questions": [{"key": "q2", "body": "and?", "follows_up": "q1"}]
            }]}"#,
        );
        let err = seed_board(&work, &settings, &path)
            .await
            .expect_err("dangling follow-up refused");
        assert!(err.to_string().contains("\"q1\""), "{err}");
        let board = hylla_fe_api::work_board::kanban_board(&work, &settings)
            .await
            .expect("board");
        assert!(board.free_cards.is_empty(), "a refused seed writes nothing");
    }
}
