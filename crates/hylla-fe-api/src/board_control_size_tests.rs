//! The person's card edit is never refused for size; every other author's
//! edit keeps the declared title and body limits.

use hylla_settings::SettingsDb;
use hylla_work::{Author, DeclaredColumns, NewCard, WorkError, WorkGraph, WorkLimits};

use super::{kanban_card_edit, writers_limits};
use crate::dto::{CardEditRequest, LinkRequest, LinkRequestTarget};
use crate::work_board::CardChangeError;

/// Three times the shipped body limit.
const LONG_BODY: usize = 60_000;
/// Half again over the shipped title limit.
const LONG_TITLE: usize = 300;

fn limits() -> WorkLimits {
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(
        hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
            .expect("limits definition"),
    );
    WorkLimits::resolve(&cascade).expect("limits")
}

async fn board() -> (WorkGraph, SettingsDb) {
    let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory_as(
        hylla_storage_sqlite::StoreRole::Work,
    )
    .await
    .expect("work store");
    let work = WorkGraph::from_storage(std::sync::Arc::new(storage))
        .await
        .expect("graph");
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    settings
        .vocab_column_declare("todo", 1000)
        .await
        .expect("column");
    (work, settings)
}

/// A card `maker` made, and the edit of it to `title` and `body` over the
/// version just made.
async fn card_and_edit(
    work: &WorkGraph,
    maker: &str,
    title: &str,
    body: &str,
) -> (hylla_model::NodeId, CardEditRequest) {
    let card = work
        .create_card(
            NewCard {
                key: format!("{maker}-card"),
                author: Author::new(maker).expect("author"),
                title: "Short".into(),
                column: "todo".into(),
                body: "short".into(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["todo"]).expect("columns"),
        )
        .await
        .expect("card");
    let request = CardEditRequest {
        card_id: card.id.as_str().to_owned(),
        card_version: card.uuid.to_string(),
        title: Some(title.to_owned()),
        body: Some(body.to_owned()),
        links: None,
        to: None,
        editors: None,
        make_project_owned: false,
    };
    (card.id, request)
}

/// The person's edit to a 300-character title and a 60,000-character body
/// lands, and both read back byte for byte. Catches the person's edit being
/// sized by the limits an agent's words keep.
#[tokio::test]
async fn the_persons_long_title_and_text_are_kept_whole() {
    let (work, settings) = board().await;
    let title = "T".repeat(LONG_TITLE);
    let body = "é\"\n".repeat(LONG_BODY / 3);
    let (id, edit) = card_and_edit(&work, hylla_work::DEVELOPER, &title, &body).await;
    let person = Author::new(hylla_work::DEVELOPER).expect("the person");
    kanban_card_edit(&work, &settings, &limits(), edit, person)
        .await
        .expect("the person's edit lands");
    let read = work.node(&id).await.expect("read back");
    assert_eq!(read.title.as_deref(), Some(title.as_str()), "title whole");
    assert_eq!(read.body, body, "text whole");
}

/// An agent's edit to the same long title, or the same long text, is refused
/// `TooLong` naming that field, and the card keeps its words. Catches the
/// person's freedom reaching any other author.
#[tokio::test]
async fn an_agents_long_title_or_text_is_refused() {
    let (work, settings) = board().await;
    let long_title = "T".repeat(LONG_TITLE);
    let long_body = "b".repeat(LONG_BODY);
    for (title, body, field) in [
        (long_title.as_str(), "short again", "title"),
        ("Short again", long_body.as_str(), "body"),
    ] {
        let (id, edit) = card_and_edit(&work, &format!("orch-{field}"), title, body).await;
        let agent = Author::new(format!("orch-{field}")).expect("agent");
        let refused = kanban_card_edit(&work, &settings, &limits(), edit, agent)
            .await
            .expect_err("an agent's long edit is refused");
        assert!(
            matches!(
                &refused,
                CardChangeError::Refused(WorkError::TooLong { field: f, .. }) if *f == field
            ),
            "{field}: {refused:?}"
        );
        let kept = work.node(&id).await.expect("read back");
        assert_eq!(kept.body, "short", "{field}: nothing written");
    }
}

/// The person's long edit that also changes the card's links lands whole,
/// link and all, while an agent's same edit is refused `TooLong` and writes
/// nothing. Catches the edit that carries links sizing the person's words, or
/// freeing an agent's.
#[tokio::test]
async fn an_edit_with_a_link_keeps_the_persons_long_words_and_refuses_an_agents() {
    let (work, settings) = board().await;
    let (linked, _) = card_and_edit(&work, "target", "Target", "words").await;
    let link = || {
        Some(vec![LinkRequest {
            key: "worked".to_owned(),
            target: LinkRequestTarget::Card {
                id: linked.as_str().to_owned(),
                title: None,
            },
        }])
    };
    let title = "T".repeat(LONG_TITLE);
    let body = "é\"\n".repeat(LONG_BODY / 3) + "[target](./ref/worked)";
    let (id, mut edit) = card_and_edit(&work, hylla_work::DEVELOPER, &title, &body).await;
    edit.links = link();
    let person = Author::new(hylla_work::DEVELOPER).expect("the person");
    kanban_card_edit(&work, &settings, &limits(), edit, person)
        .await
        .expect("the person's edit with a link lands");
    let read = work.node(&id).await.expect("read back");
    assert_eq!(read.title.as_deref(), Some(title.as_str()), "title whole");
    assert_eq!(read.body, body, "text whole");
    assert_eq!(read.links.len(), 1, "the link kept");

    let (id, mut edit) = card_and_edit(&work, "orch", &title, &body).await;
    edit.links = link();
    let agent = Author::new("orch").expect("agent");
    let refused = kanban_card_edit(&work, &settings, &limits(), edit, agent)
        .await
        .expect_err("an agent's long edit with a link is refused");
    assert!(
        matches!(
            &refused,
            CardChangeError::Refused(WorkError::TooLong { .. })
        ),
        "{refused:?}"
    );
    let kept = work.node(&id).await.expect("read back");
    assert_eq!(kept.body, "short", "nothing written");
    assert!(kept.links.is_empty(), "no link written");
}

/// Only the person's exact name frees the length of what is written: a name
/// that starts with it, such as `developer2`, keeps the declared limits.
/// Catches the exemption matched by prefix.
#[test]
fn a_name_that_starts_with_the_persons_keeps_the_declared_limits() {
    let declared = limits();
    let lookalike = Author::named("developer2").expect("an agent's name");
    assert_eq!(writers_limits(&declared, &lookalike), declared);
    let person = Author::new(hylla_work::DEVELOPER).expect("the person");
    assert_eq!(
        writers_limits(&declared, &person),
        declared.without_text_limits(),
        "control: the person is exempt"
    );
}

/// An agent named `developer2` editing its own card to a long title is
/// refused `TooLong`, and the card keeps its title. Catches the person's
/// freedom reaching a name that only starts with his.
#[tokio::test]
async fn a_lookalike_of_the_persons_name_is_refused_a_long_edit() {
    let (work, settings) = board().await;
    let title = "T".repeat(LONG_TITLE);
    let (id, edit) = card_and_edit(&work, "developer2", &title, "short again").await;
    let lookalike = Author::named("developer2").expect("an agent's name");
    let refused = kanban_card_edit(&work, &settings, &limits(), edit, lookalike)
        .await
        .expect_err("a lookalike's long title is refused");
    assert!(
        matches!(
            &refused,
            CardChangeError::Refused(WorkError::TooLong { field: "title", .. })
        ),
        "{refused:?}"
    );
    let kept = work.node(&id).await.expect("read back");
    assert_eq!(kept.title.as_deref(), Some("Short"), "nothing written");
}
