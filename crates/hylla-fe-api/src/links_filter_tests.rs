//! Card mode's filters: one column's cards only, and archived cards too, each
//! through the same sight check as every card.

use hylla_work::Author;
use serde_json::json;

use super::tests::{World, world};
use super::*;
use crate::card_write::card_comment;
use crate::dto::CardCommentRequest;

/// A first page of 50 in `mode` for `query`, written on a new public card,
/// with neither filter.
fn ask(mode: LinkMode, query: &str) -> LinkCandidatesRequest {
    LinkCandidatesRequest {
        mode,
        in_card: None,
        card_id: None,
        column: None,
        in_column: None,
        archived: false,
        query: query.to_owned(),
        cursor: None,
        limit: 50,
    }
}

/// Each card offered: its title and whether it is archived.
fn cards(page: &LinkCandidates) -> Vec<(String, bool)> {
    page.items
        .iter()
        .filter_map(|c| match c {
            LinkCandidate::Card {
                title, archived, ..
            } => Some((title.clone(), *archived)),
            _ => None,
        })
        .collect()
}

fn on_board(titles: &[&str]) -> Vec<(String, bool)> {
    titles.iter().map(|t| ((*t).to_owned(), false)).collect()
}

/// The board every test reads: two public columns and a private one, with
/// an archived card in a public and in the private column.
struct Board {
    w: World,
    alpha: String,
    secret_two: String,
}

async fn board() -> Board {
    let w = world(&[("a.txt", b"a\n"), ("plan.md", b"plan\n")]).await;
    w.settings
        .board_column_add("doing", Some("Doing"))
        .await
        .expect("doing");
    w.settings
        .board_column_add("ideas", Some("Ideas"))
        .await
        .expect("ideas");
    w.settings
        .board_column_set_private("ideas", true)
        .await
        .expect("private");
    let alpha = w.card("alpha", "Plan alpha", "todo", &["planner"]).await;
    w.card("beta", "Plan beta", "doing", &["planner"]).await;
    w.card("old", "Old plan", "todo", &["planner"]).await;
    let aardvark = w
        .card("aardvark", "Plan aardvark", "todo", &["planner"])
        .await;
    w.card("secret", "Secret plan", "ideas", &[]).await;
    let secret_two = w.card("secret2", "Secret two", "ideas", &[]).await;
    let secret_old = w.card("secret-old", "Secret old plan", "ideas", &[]).await;
    let archive = hylla_work::Board::new(&w.work, &w.settings);
    let person = Author::new("developer").expect("author");
    for id in [&aardvark, &secret_old] {
        let node = w
            .work
            .node(&crate::parse_node_id(id).expect("id"))
            .await
            .expect("card");
        archive
            .archive(&node, &person, true)
            .await
            .expect("archive");
    }
    card_comment(
        &w.work,
        &w.settings,
        &person,
        CardCommentRequest {
            card_id: alpha.clone(),
            key: "c1".to_owned(),
            text: "the plan is ready\nmore".to_owned(),
            to: Some(vec!["planner".to_owned()]),
            attachments: Vec::new(),
            markups: Vec::new(),
            label: None,
            links: Vec::new(),
        },
    )
    .await
    .expect("comment");
    Board {
        w,
        alpha,
        secret_two,
    }
}

impl Board {
    async fn get(&self, request: LinkCandidatesRequest) -> Result<LinkCandidates, LinksError> {
        link_candidates(&self.w.work, &self.w.settings, request).await
    }

    async fn cards(&self, request: LinkCandidatesRequest) -> Vec<(String, bool)> {
        cards(&self.get(request).await.expect("page"))
    }
}

#[tokio::test]
async fn in_column_keeps_only_that_columns_cards() {
    let b = board().await;
    let doing = LinkCandidatesRequest {
        in_column: Some("doing".to_owned()),
        ..ask(LinkMode::Card, "plan")
    };
    assert_eq!(b.cards(doing).await, on_board(&["Plan beta"]));
    let todo = LinkCandidatesRequest {
        in_column: Some("todo".to_owned()),
        ..ask(LinkMode::Card, "plan")
    };
    assert_eq!(b.cards(todo).await, on_board(&["Plan alpha", "Old plan"]));
}

#[tokio::test]
async fn without_the_filters_the_list_is_todays() {
    let b = board().await;
    assert_eq!(
        b.cards(ask(LinkMode::Card, "plan")).await,
        on_board(&["Plan alpha", "Plan beta", "Old plan"]),
        "every column, no archived card"
    );
    for query in ["", "plan", "  ALP", "zzz"] {
        let bare: LinkCandidatesRequest =
            serde_json::from_value(json!({"mode": "card", "query": query, "limit": 50}))
                .expect("a request without the filters");
        assert_eq!(
            b.get(bare).await.expect("bare"),
            b.get(ask(LinkMode::Card, query)).await.expect("explicit"),
            "{query:?}"
        );
    }
}

#[tokio::test]
async fn an_unknown_column_is_refused_by_name() {
    let b = board().await;
    let unknown = LinkCandidatesRequest {
        in_column: Some("nowhere".to_owned()),
        ..ask(LinkMode::Card, "plan")
    };
    let refused = b.get(unknown).await.expect_err("refused");
    assert!(
        matches!(&refused, LinksError::NotAColumn { column } if column == "nowhere"),
        "{refused:?}"
    );
    assert_eq!(
        refused.to_string(),
        "\"nowhere\" is not a column on this board"
    );
}

#[tokio::test]
async fn a_private_column_answers_what_the_writer_may_see() {
    let b = board().await;
    let public = LinkCandidatesRequest {
        card_id: Some(b.alpha.clone()),
        in_column: Some("ideas".to_owned()),
        ..ask(LinkMode::Card, "")
    };
    let page = b
        .get(public)
        .await
        .expect("a declared column is no refusal");
    assert_eq!((page.items.len(), page.total), (0, Some(0)), "{page:?}");
    let private = LinkCandidatesRequest {
        card_id: Some(b.secret_two.clone()),
        in_column: Some("ideas".to_owned()),
        ..ask(LinkMode::Card, "")
    };
    assert_eq!(b.cards(private).await, on_board(&["Secret plan"]));
}

#[tokio::test]
async fn archived_cards_come_only_when_asked_and_after_equal_matches() {
    let b = board().await;
    let off = LinkCandidatesRequest {
        archived: false,
        ..ask(LinkMode::Card, "plan")
    };
    assert_eq!(
        b.cards(off).await,
        on_board(&["Plan alpha", "Plan beta", "Old plan"])
    );
    let on = LinkCandidatesRequest {
        archived: true,
        ..ask(LinkMode::Card, "plan")
    };
    assert_eq!(
        b.cards(on).await,
        [
            ("Plan alpha".to_owned(), false),
            ("Plan beta".to_owned(), false),
            ("Plan aardvark".to_owned(), true),
            ("Old plan".to_owned(), false),
        ],
        "rank first, then the board before the archive, then title"
    );
}

#[tokio::test]
async fn an_archived_private_card_stays_out_of_public_text() {
    let b = board().await;
    let public = LinkCandidatesRequest {
        archived: true,
        ..ask(LinkMode::Card, "secret")
    };
    assert_eq!(b.cards(public).await, []);
    let private = LinkCandidatesRequest {
        card_id: Some(b.secret_two.clone()),
        archived: true,
        ..ask(LinkMode::Card, "secret")
    };
    assert_eq!(
        b.cards(private).await,
        [
            ("Secret plan".to_owned(), false),
            ("Secret old plan".to_owned(), true),
        ]
    );
}

#[tokio::test]
async fn every_card_says_whether_it_is_archived_and_the_request_stays_strict() {
    let b = board().await;
    let page = b
        .get(LinkCandidatesRequest {
            archived: true,
            ..ask(LinkMode::Card, "")
        })
        .await
        .expect("page");
    let sent = serde_json::to_value(&page).expect("json");
    let items = sent["items"].as_array().expect("items");
    assert_eq!(items.len(), 4, "{sent}");
    for item in items {
        assert!(item["archived"].is_boolean(), "{item}");
    }
    let bare: LinkCandidatesRequest =
        serde_json::from_value(json!({"mode": "card", "limit": 5})).expect("bare");
    assert_eq!((bare.in_column, bare.archived), (None, false));
    let typo = serde_json::from_value::<LinkCandidatesRequest>(
        json!({"mode": "card", "limit": 5, "in_colum": "todo"}),
    );
    assert!(typo.is_err(), "an unknown field is refused");
}

#[tokio::test]
async fn both_filters_together_page_the_filtered_list() {
    let b = board().await;
    let both = |cursor| LinkCandidatesRequest {
        in_column: Some("todo".to_owned()),
        archived: true,
        cursor,
        limit: 1,
        ..ask(LinkMode::Card, "plan")
    };
    let mut seen = Vec::new();
    let mut cursor = None;
    loop {
        let page = b.get(both(cursor)).await.expect("page");
        assert_eq!(page.total, Some(3), "{page:?}");
        seen.extend(cards(&page));
        match page.next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(
        seen,
        [
            ("Plan alpha".to_owned(), false),
            ("Plan aardvark".to_owned(), true),
            ("Old plan".to_owned(), false),
        ]
    );
}

#[tokio::test]
async fn comments_and_files_ignore_the_filters() {
    let b = board().await;
    let comments = LinkCandidatesRequest {
        in_card: Some(b.alpha.clone()),
        ..ask(LinkMode::Comment, "")
    };
    let files = ask(LinkMode::File, "");
    for plain in [comments, files] {
        let today = b.get(plain.clone()).await.expect("today");
        assert!(!today.items.is_empty(), "{today:?}");
        for column in ["doing", "nowhere"] {
            let filtered = LinkCandidatesRequest {
                in_column: Some(column.to_owned()),
                archived: true,
                ..plain.clone()
            };
            assert_eq!(
                b.get(filtered).await.expect("filtered"),
                today,
                "{:?} with {column:?}",
                plain.mode
            );
        }
    }
}
