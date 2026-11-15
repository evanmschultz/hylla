//! A person's link to an archived card, or to an entry on one, through the
//! desktop write path and read back as the page reads it. The `[[` picker
//! offers archived cards, so such a link is a normal card or comment link.

use super::*;

impl World {
    /// Archives the card `card_id` as the person.
    async fn archive(&self, card_id: &str) {
        let id = crate::parse_node_id(card_id).expect("card id");
        let node = self.work.node(&id).await.expect("card");
        hylla_work::Board::new(&self.work, &self.settings)
            .archive(&node, &person(), true)
            .await
            .expect("archive");
    }

    /// The links the comment `node_id` on this world's card reads back with.
    async fn links_of(&self, node_id: &str) -> Vec<KanbanLink> {
        self.comments()
            .await
            .into_iter()
            .find(|c| c.id == node_id)
            .expect("the linking comment")
            .links
    }
}

fn card_link(key: &str, id: &str) -> LinkRequest {
    LinkRequest {
        key: key.to_owned(),
        target: LinkRequestTarget::Card {
            id: id.to_owned(),
            title: None,
        },
    }
}

/// A link to a card archived before the write is accepted, and reads back as
/// a card link naming that card by its title.
#[tokio::test]
async fn a_link_to_an_archived_card_reads_back_as_a_card_link() {
    let w = world().await;
    let gone = w.todo_card("gone").await;
    w.archive(&gone).await;
    let made = w
        .comment("c-archived", &["planner"], vec![card_link("r1", &gone)])
        .await
        .expect("a link to an archived card is accepted");
    assert_eq!(
        w.links_of(&made.node_id).await,
        vec![KanbanLink {
            key: "r1".to_owned(),
            target: KanbanLinkTarget::Card {
                id: gone.clone(),
                title: Some("Card gone".to_owned()),
            },
        }]
    );
}

/// A link made while its card is on the board still reads back as a card
/// link naming it by its title once that card is archived.
#[tokio::test]
async fn a_link_to_a_card_archived_later_still_reads_back_as_a_card_link() {
    let w = world().await;
    let later = w.todo_card("later").await;
    let made = w
        .comment("c-later", &["planner"], vec![card_link("r1", &later)])
        .await
        .expect("a link to a card on the board");
    let linked = vec![KanbanLink {
        key: "r1".to_owned(),
        target: KanbanLinkTarget::Card {
            id: later.clone(),
            title: Some("Card later".to_owned()),
        },
    }];
    assert_eq!(w.links_of(&made.node_id).await, linked, "control: before");
    w.archive(&later).await;
    assert_eq!(w.links_of(&made.node_id).await, linked, "after archiving");
}

/// A link to a comment on a card archived before the write is accepted, and
/// reads back as a comment link naming that entry and its card.
#[tokio::test]
async fn a_link_to_a_comment_on_an_archived_card_reads_back_as_a_comment_link() {
    let w = world().await;
    let gone = w.todo_card("gone").await;
    let said = card_comment(
        &w.work,
        &w.settings,
        &person(),
        CardCommentRequest {
            card_id: gone.clone(),
            key: "on-gone".to_owned(),
            text: "Said before it was archived".to_owned(),
            to: Some(vec!["planner".to_owned()]),
            attachments: Vec::new(),
            markups: Vec::new(),
            label: None,
            links: Vec::new(),
        },
    )
    .await
    .expect("a comment on the card");
    w.archive(&gone).await;
    let made = w
        .comment(
            "c-entry",
            &["planner"],
            vec![LinkRequest {
                key: "r1".to_owned(),
                target: LinkRequestTarget::Comment {
                    id: said.node_id.clone(),
                },
            }],
        )
        .await
        .expect("a link to a comment on an archived card is accepted");
    assert_eq!(
        w.links_of(&made.node_id).await,
        vec![KanbanLink {
            key: "r1".to_owned(),
            target: KanbanLinkTarget::Comment {
                id: said.node_id.clone(),
                entry: Some(crate::dto::KanbanLinkedEntry::Comment),
                card_id: Some(gone.clone()),
            },
        }]
    );
}
