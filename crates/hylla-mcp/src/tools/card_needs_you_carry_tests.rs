//! An agent moving the person's card into a column that asks him carries the
//! card's own words into the question whole: the board never refuses or cuts
//! the person's text for size. Every other check on the carried card still
//! runs, and an agent's own new words keep the declared limits on the same
//! routes.

use std::sync::Arc;

use hylla_config::{Cascade, Layer, WORK_LIMITS_DEFAULTS_TOML};

use super::*;
use crate::ScopeBinding;

pub(super) const AGENT: &str = "orch";
/// Three times the shipped body limit.
const LONG: usize = 60_000;

/// A serve with the shipped columns and limits, over a board holding one card
/// the person wrote in `backlog` with a body of [`LONG`] characters. Returns
/// the serve, that body, and the name of a column that asks the person.
pub(super) async fn served_with_the_persons_long_card() -> (HyllaServer, String, String) {
    let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory_as(
        hylla_storage_sqlite::StoreRole::Work,
    )
    .await
    .expect("work store");
    let work = WorkGraph::from_storage(Arc::new(storage))
        .await
        .expect("graph");
    let settings = hylla_settings::SettingsDb::open_in_memory()
        .await
        .expect("settings");
    settings
        .seed_default_board_delivery()
        .await
        .expect("delivery policy");
    let columns = hylla_work::board_columns(&settings).await.expect("columns");
    let waiting = columns
        .list()
        .iter()
        .find(|column| column.needs_human)
        .expect("a column asks the person")
        .name
        .clone();
    let body = "é".repeat(LONG);
    work.create_card(
        hylla_work::NewCard {
            key: "long".into(),
            author: Author::new(hylla_work::DEVELOPER).expect("the person"),
            title: "The person's long card".into(),
            column: "backlog".into(),
            body: body.clone(),
            to: Vec::new(),
        },
        &columns.declared().expect("declared"),
    )
    .await
    .expect("the person's card");
    let corpus = hylla_storage_sqlite::SqliteStorage::open_in_memory()
        .await
        .expect("corpus");
    let mut limits = Cascade::new();
    limits.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(corpus))
        .with_notify(hylla_config::NotifyConfig::Disabled)
        .with_settings(settings)
        .with_work_limits(WorkLimits::resolve(&limits).expect("limits"))
        .with_work(work);
    (server, body, waiting)
}

/// The person's 60,000-character card moves into the column that asks him,
/// and its question holds the card's text byte for byte. Catches a move that
/// checks the card's stored text against the limits an agent's words keep.
#[tokio::test]
async fn an_agent_moves_the_persons_long_card_to_ask_him_and_its_text_is_carried_whole() {
    let (server, body, waiting) = served_with_the_persons_long_card().await;
    let moved = server
        .run_card_move(CardMoveParams {
            card_key: "long".into(),
            author: AGENT.into(),
            column: waiting.clone(),
            position: None,
            ask: None,
        })
        .await
        .expect("the move lands");
    assert_eq!(moved.state.column, waiting);
    let asked = moved.state.needs_you.expect("the move asks the person");
    assert!(asked.raised, "a new question is raised");
    let id = crate::tools::search::parse_node_id(asked.question_id);
    let question = server
        .work_graph()
        .expect("work graph")
        .node(&id)
        .await
        .expect("the question");
    assert_eq!(question.body, body, "the card's text carried whole");
}

/// An agent's own new words over the shipped body limit are still refused
/// `too-long`: a card it makes in the column that asks the person, and a
/// question it asks on the person's card. Catches the person's freedom
/// leaking to every writer.
#[tokio::test]
async fn an_agents_own_long_words_on_the_same_routes_are_still_refused() {
    let (server, _, waiting) = served_with_the_persons_long_card().await;
    let over = "x".repeat(20_001);
    let made = server
        .run_card_create(CardCreateParams {
            card_id: Some("agents-long".into()),
            author: AGENT.into(),
            column: waiting,
            title: "An agent's long card".into(),
            body: over.clone(),
            ..CardCreateParams::default()
        })
        .await
        .expect_err("an agent's long card is refused");
    assert_eq!(made.code(), "too-long", "{made:?}");
    let asked = server
        .run_question_ask(QuestionAskParams {
            card_id: "long".into(),
            author: AGENT.into(),
            title: "Which one?".into(),
            body: over,
            ..QuestionAskParams::default()
        })
        .await
        .expect_err("an agent's long question is refused");
    assert_eq!(asked.code(), "too-long", "{asked:?}");
}

/// A card whose stored title is not one plain line is still refused the move
/// into the column that asks the person, `title-invalid`, and stays where it
/// was with no question raised: the carry lifts only the size check. Catches a
/// carry that skips every check, so the move lands and then cannot ask.
#[tokio::test]
async fn a_carried_card_that_cannot_be_asked_is_refused_the_move_and_stays() {
    let (server, _, waiting) = served_with_the_persons_long_card().await;
    let work = server.work_graph().expect("work graph");
    let id = work.id_for(WorkNodeKind::Card, "long").expect("id");
    let scope = hylla_model::Scope::Artifact(
        hylla_model::ArtifactRef::new("hylla.work", "main").expect("scope"),
    );
    let mut row = work.storage().get_node(&scope, &id).await.expect("row");
    let mut payload: serde_json::Value =
        serde_json::from_str(row.core.content.as_deref().expect("payload")).expect("json");
    payload["title"] = serde_json::json!("two\nlines");
    row.core.content = Some(payload.to_string());
    let next = work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1;
    let next = Snapshot::committed(next).expect("next write");
    row.version = hylla_model::SnapshotWindow::open(next);
    work.storage()
        .apply(hylla_model::ChangeSet {
            scope,
            nodes: vec![row],
            edges: Vec::new(),
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("a stored title no write makes");
    let read = work.node(&id).await.expect("read");
    assert_eq!(read.title.as_deref(), Some("two\nlines"), "control");

    let refused = server
        .run_card_move(CardMoveParams {
            card_key: "long".into(),
            author: AGENT.into(),
            column: waiting,
            position: None,
            ask: None,
        })
        .await
        .expect_err("a card that cannot be asked is refused the move");
    assert_eq!(refused.code(), "title-invalid", "{refused:?}");
    let kept = work.node(&id).await.expect("read");
    assert_eq!(kept.column.as_deref(), Some("backlog"), "the card stays");
    let asked = work
        .nodes_of(WorkNodeKind::Question)
        .await
        .expect("questions");
    assert!(asked.is_empty(), "no question raised: {asked:?}");
}
