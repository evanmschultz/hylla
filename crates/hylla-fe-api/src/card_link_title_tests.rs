//! A card link reads with the card's title as it is now, archived or not, and
//! without one once the card is gone. The title is never stored: a link sent
//! with one is taken, and the link holds only the id.

use super::*;

impl World {
    /// The links the comment `node_id` on this world's card reads back with.
    async fn titled_links_of(&self, node_id: &str) -> Vec<KanbanLink> {
        self.comments()
            .await
            .into_iter()
            .find(|c| c.id == node_id)
            .expect("the linking comment")
            .links
    }

    /// A comment on this world's card linking the card `id`, sent with `title`.
    async fn link_card(&self, key: &str, id: &str, title: Option<&str>) -> String {
        self.comment(
            key,
            &["planner"],
            vec![LinkRequest {
                key: "r1".to_owned(),
                target: LinkRequestTarget::Card {
                    id: id.to_owned(),
                    title: title.map(str::to_owned),
                },
            }],
        )
        .await
        .expect("a card link")
        .node_id
    }
}

fn titled(id: &str, title: &str) -> Vec<KanbanLink> {
    vec![KanbanLink {
        key: "r1".to_owned(),
        target: KanbanLinkTarget::Card {
            id: id.to_owned(),
            title: Some(title.to_owned()),
        },
    }]
}

/// A link to an open card reads with its title, and with its new title once
/// the card is renamed.
#[tokio::test]
async fn a_card_link_reads_with_the_title_the_card_has_now() {
    let w = world().await;
    let open = w.todo_card("open").await;
    let made = w.link_card("c-open", &open, None).await;
    assert_eq!(
        w.titled_links_of(&made).await,
        titled(&open, "Card open"),
        "before"
    );
    let node = w
        .work
        .node(&crate::parse_node_id(&open).expect("id"))
        .await
        .expect("card");
    hylla_work::Board::new(&w.work, &w.settings)
        .edit(
            &node,
            &person(),
            Some("Renamed".to_owned()),
            None,
            &limits(),
        )
        .await
        .expect("rename");
    assert_eq!(
        w.titled_links_of(&made).await,
        titled(&open, "Renamed"),
        "after the rename"
    );
}

/// A card link to a card with no open row reads with no `title` key at all.
/// A linked card cannot be deleted, so the read's own lookup is given a view
/// the deleted card is gone from; a card still there is the control.
#[tokio::test]
async fn a_link_to_a_deleted_card_reads_with_no_title() {
    let w = world().await;
    let gone = w.todo_card("gone").await;
    let gone_id = crate::parse_node_id(&gone).expect("id");
    let node = w.work.node(&gone_id).await.expect("card");
    w.work.delete_card(&node).await.expect("delete");
    let here_id = crate::parse_node_id(&w.card_id).expect("id");
    let head = crate::work_board::BoardView::read(&w.work)
        .await
        .expect("view")
        .head;
    let link = |key: &str, id: &hylla_model::NodeId| hylla_work::Link {
        key: key.to_owned(),
        target: hylla_work::LinkTarget::Card { id: id.clone() },
    };
    let read = crate::work_board::kanban_links(
        vec![link("gone", &gone_id), link("here", &here_id)],
        |_| Ok(true),
        |id| crate::work_board::card_title_now(&head, id),
    )
    .expect("links");
    let json = serde_json::to_value(&read).expect("json");
    assert_eq!(
        json,
        serde_json::json!([
            {"key": "gone", "target": {"kind": "card", "id": gone}},
            {"key": "here", "target": {"kind": "card", "id": w.card_id, "title": "Links"}},
        ])
    );
}

/// The write takes a card link sent with a title or without one, and stores
/// neither title: the link holds the id, and reads with the card's own title.
#[tokio::test]
async fn a_title_sent_with_a_card_link_is_taken_and_never_stored() {
    let w = world().await;
    let other = w.todo_card("other").await;
    let sent: [LinkRequest; 2] = [
        serde_json::from_value(serde_json::json!({
            "key": "r1", "target": {"kind": "card", "id": other, "title": "Forged"}
        }))
        .expect("a card link with a title decodes"),
        serde_json::from_value(serde_json::json!({
            "key": "r1", "target": {"kind": "card", "id": other}
        }))
        .expect("a card link without a title decodes"),
    ];
    for (key, request) in ["c-with", "c-without"].into_iter().zip(sent) {
        let made = w
            .comment(key, &["planner"], vec![request])
            .await
            .expect("the write takes it")
            .node_id;
        assert_eq!(w.titled_links_of(&made).await, titled(&other, "Card other"));
        let stored = w
            .work
            .node(&crate::parse_node_id(&made).expect("id"))
            .await
            .expect("comment")
            .links;
        assert_eq!(
            stored,
            vec![hylla_work::Link {
                key: "r1".to_owned(),
                target: hylla_work::LinkTarget::Card {
                    id: crate::parse_node_id(&other).expect("id"),
                },
            }],
            "{key}: the link holds only the id"
        );
        let words = serde_json::to_string(&stored).expect("json");
        assert!(!words.contains("Forged"), "{key}: {words}");
    }
}

/// The card variant as it read before it carried a title, with the real
/// enum's serde attributes.
#[derive(Debug, PartialEq, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum OldTarget {
    Card { id: String },
}

/// The same, refusing unknown keys: the control that shows the probe tells
/// a tolerant decoder from a strict one.
#[derive(Debug, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum StrictOldTarget {
    Card {
        #[allow(dead_code, reason = "decoded only to be refused")]
        id: String,
    },
}

/// A reader built before titles decodes a card link that has one; a link
/// without one decodes into today's type, and today's type writes no `title`
/// key when it has none.
#[test]
fn a_card_link_title_is_wire_compatible_both_ways() {
    let with = serde_json::json!({"kind": "card", "id": "c1", "title": "Plan"});
    assert_eq!(
        serde_json::from_value::<OldTarget>(with.clone()).expect("the old shape takes it"),
        OldTarget::Card {
            id: "c1".to_owned()
        }
    );
    let strict = serde_json::from_value::<StrictOldTarget>(with);
    assert!(strict.is_err(), "control: a strict decoder refuses it");

    let without = serde_json::json!({"kind": "card", "id": "c1"});
    let new: KanbanLinkTarget =
        serde_json::from_value(without.clone()).expect("the new type takes the old shape");
    assert_eq!(
        new,
        KanbanLinkTarget::Card {
            id: "c1".to_owned(),
            title: None,
        }
    );
    assert_eq!(serde_json::to_value(&new).expect("json"), without);
}
