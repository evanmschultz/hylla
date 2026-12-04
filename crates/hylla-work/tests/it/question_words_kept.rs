//! The answer to a question a card raised about itself keeps the words the
//! question showed as it landed, so a later read of the question needs no
//! history of the card. Real SQLite, through the public surface only.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{ArtifactRef, Scope};
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewWorkNode, Sight, WorkEdgeKind, WorkGraph, WorkLimits,
    WorkNode, WorkNodeKind,
};

use crate::scoped_reads::rows_read;

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

async fn open(dir: &tempfile::TempDir) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph")
}

fn who(name: &str) -> Author {
    Author::new(name).expect("author")
}

fn limits() -> WorkLimits {
    WorkLimits::resolve(&cascade()).expect("limits")
}

async fn card(work: &WorkGraph, key: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: who("orch"),
            title: "Original choice".to_owned(),
            column: "todo".to_owned(),
            body: "Original body".to_owned(),
            to: Vec::new(),
        },
        &DeclaredColumns::new(["todo", "doing"]).expect("declared columns"),
    )
    .await
    .expect("card")
}

async fn edit(work: &WorkGraph, card: &WorkNode, title: &str, body: &str) -> WorkNode {
    let settings = hylla_settings::SettingsDb::open_in_memory()
        .await
        .expect("settings");
    hylla_work::Board::new(work, &settings)
        .edit(
            card,
            &who("orch"),
            Some(title.into()),
            Some(body.into()),
            &limits(),
        )
        .await
        .expect("edit")
}

/// The answer row's stored text, as an older build would read it.
async fn stored(work: &WorkGraph, id: &hylla_model::NodeId) -> serde_json::Value {
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
    let row = work.storage().get_node(&scope, id).await.expect("row");
    serde_json::from_str(row.core.content.as_deref().expect("payload")).expect("json")
}

/// The question's words for the person, by a plain read and by a prepared
/// one, each with the payload rows it read beyond the view it was given.
async fn words_and_rows(
    work: &WorkGraph,
    question: &WorkNode,
    card: &hylla_model::NodeId,
) -> Vec<((Option<String>, String), u64)> {
    let head = work.head().await.expect("head");
    let (plain, plain_rows) = rows_read(
        work,
        head.card_question_words(&Sight::person(), question, card),
    )
    .await;
    let mut prepared = head.clone();
    let (ready, prepare_rows) = rows_read(
        work,
        prepared.prepare_card_question_words(&Sight::person(), std::slice::from_ref(card)),
    )
    .await;
    ready.expect("prepare");
    let shown = prepared
        .card_question_words(&Sight::person(), question, card)
        .await
        .expect("prepared words");
    vec![
        (plain.expect("plain words"), plain_rows),
        (shown, prepare_rows),
    ]
}

/// Asked, edited, answered, edited again: the question keeps the words it
/// showed when the answer landed, from the answer's own row, with no read of
/// the card's history, and keeps them once the file is opened again.
#[tokio::test]
async fn an_answered_question_reads_its_kept_words_and_no_history() {
    let dir = tempfile::tempdir().expect("dir");
    let work = open(&dir).await;
    let original = card(&work, "kept-words").await;
    let question = work
        .ask_about_card(&original, who("orch"), &limits(), None)
        .await
        .expect("ask");
    let before_answer = edit(&work, &original, "Changed choice", "").await;
    let answer = work
        .answer(&question, who("orch"), "yes")
        .await
        .expect("answer");
    edit(&work, &before_answer, "A later choice", "Later body").await;

    let asked = (
        Some("Changed choice".to_owned()),
        "Changed choice".to_owned(),
    );
    for (step, (words, rows)) in words_and_rows(&work, &question, &original.id)
        .await
        .into_iter()
        .enumerate()
    {
        assert_eq!(words, asked, "read {step}: the words as the answer landed");
        assert_eq!(rows, 0, "read {step}: no history of the card is read");
    }
    assert_eq!(
        stored(&work, &answer.id).await["question_words"],
        serde_json::json!({
            "title": "Changed choice",
            "body": "Changed choice",
            "column": "todo",
        }),
        "the answer row keeps the words, the column and no private mark"
    );

    drop(work);
    let work = open(&dir).await;
    for (step, (words, rows)) in words_and_rows(&work, &question, &original.id)
        .await
        .into_iter()
        .enumerate()
    {
        assert_eq!(words, asked, "re-opened, read {step}");
        assert_eq!(rows, 0, "re-opened, read {step}: no history read");
    }
}

/// An answer written before answers kept the words (the row an older build
/// writes) still shows the words from just before it, through the card's
/// history.
#[tokio::test]
async fn an_answer_without_kept_words_reads_the_cards_history() {
    let dir = tempfile::tempdir().expect("dir");
    let work = open(&dir).await;
    let original = card(&work, "old-answer").await;
    let question = work
        .ask_about_card(&original, who("orch"), &limits(), None)
        .await
        .expect("ask");
    let answer = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Answer,
                key: "old-answer".into(),
                author: who("orch"),
                body: "yes".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::Answers, question.id.clone())],
        )
        .await
        .expect("old answer");
    assert!(
        stored(&work, &answer.id)
            .await
            .get("question_words")
            .is_none(),
        "the old shape keeps no words"
    );
    edit(&work, &original, "A later choice", "Later body").await;

    for (step, (words, rows)) in words_and_rows(&work, &question, &original.id)
        .await
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            words,
            (
                Some("Original choice".to_owned()),
                "Original body".to_owned()
            ),
            "read {step}: the words just before the answer"
        );
        assert!(rows > 0, "read {step}: the card's history is read");
    }
}

/// An open question follows its card's words as they are now, and reads
/// nothing to do so.
#[tokio::test]
async fn an_open_question_follows_its_cards_words() {
    let dir = tempfile::tempdir().expect("dir");
    let work = open(&dir).await;
    let original = card(&work, "open-words").await;
    let question = work
        .ask_about_card(&original, who("orch"), &limits(), None)
        .await
        .expect("ask");
    let edited = edit(&work, &original, "Changed choice", "Changed body").await;
    for (step, (words, rows)) in words_and_rows(&work, &question, &original.id)
        .await
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            words,
            (Some("Changed choice".to_owned()), "Changed body".to_owned()),
            "read {step}"
        );
        assert_eq!(rows, 0, "read {step}");
    }
    edit(&work, &edited, "Later choice", "Later body").await;
    for (step, (words, _)) in words_and_rows(&work, &question, &original.id)
        .await
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            words,
            (Some("Later choice".to_owned()), "Later body".to_owned()),
            "read {step}: still the card's words now"
        );
    }
}
