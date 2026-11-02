//! `--seed-board <path>`: writes the board cards and questions a DECLARED file
//! names into the work graph, through the same `WorkGraph` calls the card tools
//! make, so the browser tier has a card tied to no run with questions to answer.
//!
//! Test-only by construction: the questions stand in for what an agent would
//! ask, which is why the file carries an `honesty` field read back into the log.
//! A follow-up is a question with a `caused_by` edge to the question it replies
//! to, declared by that question's key. A card's `attachments` are files it
//! links to, by path relative to the seed file, recorded as the card tools
//! record them: by reference, never copied.

use std::collections::BTreeMap;

use camino::Utf8PathBuf;
use hylla_fe_api::{
    AttachPolicy, AttachmentFile, Author, DeclaredColumns, NewCard, NewWorkNode, WorkEdgeKind,
    WorkGraph, WorkNodeKind, probe_all,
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
    /// Files the card links to, relative to the seed file's own directory.
    #[serde(default)]
    attachments: Vec<Utf8PathBuf>,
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
    let files = probe_attachments(&decl, settings, path).await?;
    let columns = DeclaredColumns::new(
        settings
            .vocab_column_list(None)
            .await?
            .items
            .into_iter()
            .map(|c| c.name),
    )?;
    let author = Author::new(decl.author)?;

    for (card, files) in decl.cards.into_iter().zip(files) {
        let made = work
            .create_card(
                NewCard {
                    key: card.key,
                    author: author.clone(),
                    title: card.title,
                    column: card.column,
                    body: card.body,
                    to: Vec::new(),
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
                        to: Vec::new(),
                    },
                    &links,
                )
                .await?;
            asked.insert(question.key, node.id);
        }
        let linked = files.len();
        for file in files {
            work.attach(&made.id, author.clone(), file).await?;
        }
        tracing::info!(
            card = %made.id,
            questions = asked.len(),
            attachments = linked,
            "seeded board card"
        );
    }
    tracing::info!(honesty = %decl.honesty, "board seed landed");
    Ok(())
}

/// Every card's files, probed against the declared size limit before any
/// write, in card order, so a missing file refuses the seed with nothing
/// written. No attachments needs no limit.
async fn probe_attachments(
    decl: &BoardSeedDecl,
    settings: &SettingsDb,
    seed: &Utf8PathBuf,
) -> Result<Vec<Vec<AttachmentFile>>, BoxError> {
    if decl.cards.iter().all(|c| c.attachments.is_empty()) {
        return Ok(decl.cards.iter().map(|_| Vec::new()).collect());
    }
    let limits = settings
        .attachment_limits()
        .await?
        .ok_or("--seed-board declares attachments, but no attachment size limit is declared")?;
    // Absolute, since an attachment is recorded by the path it was probed at,
    // and the seed is often named relative to where the server started.
    let seed = seed
        .canonicalize_utf8()
        .map_err(|e| format!("--seed-board cannot resolve {seed}: {e}"))?;
    let base = seed
        .parent()
        .ok_or_else(|| format!("--seed-board {seed} has no parent directory"))?;
    let mut out = Vec::with_capacity(decl.cards.len());
    for card in &decl.cards {
        let paths = card
            .attachments
            .iter()
            .map(|p| base.join(p).into_std_path_buf())
            .collect();
        let files = probe_all(paths, AttachPolicy::new(limits.max_bytes))
            .await
            .map_err(|e| format!("--seed-board card {:?}: {e}", card.key))?;
        out.push(files);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_storage_sqlite::SqliteStorage;

    use super::*;

    async fn stores() -> (WorkGraph, SettingsDb) {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
    /// question, a card to delete with no thread, a card the board-poll spec
    /// deletes while the board is open, a card linking to files, and a card
    /// linking to one file of its own to be asked about; for the phone only, a
    /// short question under a title that wraps; and one card per phone project
    /// per layout case that types, since a draft follows the person across
    /// browsers and a test that measures needs the seeded shape.
    #[tokio::test]
    async fn the_shipped_fixture_reads_back_as_board_cards_with_a_follow_up() {
        let (work, settings) = stores().await;
        settings
            .seed_default_attachment_limits()
            .await
            .expect("limits");
        // Relative, as the e2e tier names it: the test runs in the crate dir.
        assert_eq!(
            std::env::current_dir().expect("cwd"),
            std::path::Path::new(hylla_config::source_root::test_package_dir_str())
        );
        let fixture = Utf8PathBuf::from("../../fixtures/e2e-seed-board.json");
        seed_board(&work, &settings, &fixture).await.expect("seed");

        let board = hylla_fe_api::work_board::kanban_board(&work, &settings, None)
            .await
            .expect("board");
        assert_eq!(board.free_cards.len(), 37, "{:?}", board.free_cards);
        assert_eq!(
            board
                .free_cards
                .iter()
                .filter(|c| c.id.contains("/e2e-poll-") && c.questions.is_empty())
                .count(),
            3,
            "one card per viewport with no thread, for the board-poll spec"
        );
        let with_prefix = |prefix: &str| -> Vec<_> {
            board
                .free_cards
                .iter()
                .filter(|c| c.id.contains(prefix))
                .collect()
        };
        let (long, delete, linked, files, short_tall) = (
            with_prefix("/e2e-long-"),
            with_prefix("/e2e-delete-"),
            with_prefix("/e2e-board-"),
            with_prefix("/e2e-attach-"),
            with_prefix("/e2e-shorttall-"),
        );
        assert_eq!(
            (
                long.len(),
                delete.len(),
                linked.len(),
                files.len(),
                short_tall.len()
            ),
            (3, 3, 3, 3, 1)
        );
        // What these cards exist to measure is their shape: an agent's card
        // that goes to no one and has no text, so no extra header key or
        // delivery line takes the room.
        let measured = with_prefix("/e2e-measure-");
        for key in [
            "header-390x844-mobile-375x667",
            "header-375x667-mobile-375x667",
            "header-390x844-webkit-375x667",
            "header-375x667-webkit-375x667",
            "wrap-mobile-375x667",
            "wrap-webkit-375x667",
        ] {
            let suffix = format!("/e2e-measure-{key}");
            assert_eq!(
                measured.iter().filter(|c| c.id.ends_with(&suffix)).count(),
                1,
                "{key}"
            );
        }
        assert_eq!(measured.len(), 6, "{measured:?}");
        for card in &measured {
            assert_eq!(
                (
                    card.author.as_str(),
                    card.body.as_str(),
                    card.column.as_str(),
                    card.questions.len()
                ),
                ("e2e-orchestrator", "", "waiting_on_human", 1),
                "{card:?}"
            );
            assert!(card.to.is_empty(), "{card:?}");
            assert!(card.comments.is_empty(), "{card:?}");
        }
        // One card each to move and to archive per viewport, WebKit's too,
        // with no thread, so each project changes ITS OWN card.
        for prefix in ["/e2e-move-", "/e2e-archive-"] {
            let cards = with_prefix(prefix);
            assert_eq!(cards.len(), 6, "{prefix}");
            assert!(
                cards
                    .iter()
                    .all(|c| c.column == "backlog" && c.questions.is_empty()),
                "{prefix}: {cards:?}"
            );
        }
        for card in &files {
            // In the order the seed attached them.
            let kinds: Vec<_> = card
                .attachments
                .iter()
                .map(|a| (a.file_name.as_str(), a.media_type.as_str()))
                .collect();
            assert_eq!(
                kinds,
                [
                    ("128x128.png", "image/png"),
                    ("README.md", "text/markdown"),
                    ("twelve-pages.pdf", "application/pdf"),
                ],
                "{card:?}"
            );
        }
        // One file each, each in a folder of its own: a yes to "trust this
        // folder?" covers the folder the file is in (DL-428, DL-677), so a
        // shared folder would let one viewport's answer reach another's test.
        // And none inside a folder the files cards' setup trusts, which would
        // open it with no question at all.
        let ask_first: std::collections::BTreeSet<&str> = with_prefix("/e2e-trust-")
            .iter()
            .map(|card| {
                let [only] = card.attachments.as_slice() else {
                    panic!("one file per ask-first card: {card:?}");
                };
                assert_eq!(only.media_type, "application/pdf", "{card:?}");
                only.folder.as_str()
            })
            .collect();
        assert_eq!(ask_first.len(), 3, "{ask_first:?}");
        let trusted_by_setup: std::collections::BTreeSet<&str> = files
            .iter()
            .flat_map(|card| card.attachments.iter().map(|a| a.folder.as_str()))
            .collect();
        for folder in &ask_first {
            for shared in &trusted_by_setup {
                assert!(
                    !camino::Utf8Path::new(folder).starts_with(shared),
                    "{folder} sits inside {shared}, which the files cards' setup trusts"
                );
            }
        }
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
        let board = hylla_fe_api::work_board::kanban_board(&work, &settings, None)
            .await
            .expect("board");
        assert!(board.free_cards.is_empty(), "a refused seed writes nothing");
    }

    /// A missing file refuses the whole seed before any card lands, as does an
    /// attachment with no declared size limit to check it against.
    #[tokio::test]
    async fn a_missing_attachment_or_limit_refuses_with_nothing_written() {
        let (work, settings) = stores().await;
        let decl = r#"{"author": "seed", "honesty": "test", "cards": [
            {"key": "a", "title": "A", "column": "backlog", "body": "", "questions": []},
            {"key": "b", "title": "B", "column": "backlog", "body": "", "questions": [],
             "attachments": ["gone.png"]}
        ]}"#;
        let path = write_decl(decl);

        let err = seed_board(&work, &settings, &path)
            .await
            .expect_err("no limit declared");
        assert!(err.to_string().contains("size limit"), "{err}");

        settings
            .seed_default_attachment_limits()
            .await
            .expect("limits");
        let err = seed_board(&work, &settings, &path)
            .await
            .expect_err("missing file refused");
        assert!(err.to_string().contains("gone.png"), "{err}");
        let board = hylla_fe_api::work_board::kanban_board(&work, &settings, None)
            .await
            .expect("board");
        assert!(board.free_cards.is_empty(), "a refused seed writes nothing");
    }
}
