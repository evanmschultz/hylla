//! Comment mode without a card: the entries on every card the writer may see
//! whose text holds the typed words, on both board-file formats, through the
//! real storage adapter and settings store.

use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat};
use hylla_work::{
    Author, EntryMeta, ItemLinks, NewQuestion, NewWorkNode, WorkLimits, WorkNodeKind,
};
use serde_json::{Value, json};

use super::tests::{World, world_on};
use super::*;
use crate::work_board::kanban_card;

/// A first page of 50 comments for `query`, searched across the board, written
/// on a new public card, with neither filter.
fn ask(query: &str) -> LinkCandidatesRequest {
    LinkCandidatesRequest {
        mode: LinkMode::Comment,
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

fn limits() -> WorkLimits {
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(
        hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("limits"),
    );
    WorkLimits::resolve(&cascade).expect("limits")
}

/// The board every test reads: two public columns and a private one, a card
/// archived, and on the cards comments, a question, its answer and an outcome.
struct Board {
    w: World,
    alpha: String,
    secret: String,
    old: String,
}

impl Board {
    async fn on(format: BoardFormat) -> Self {
        let w = world_on(&[("a.txt", b"a\n")], Some(format)).await;
        for (column, label) in [("doing", "Doing"), ("ideas", "Ideas")] {
            w.settings
                .board_column_add(column, Some(label))
                .await
                .expect("column");
        }
        w.settings
            .board_column_set_private("ideas", true)
            .await
            .expect("private");
        let alpha = w.card("alpha", "Plan alpha", "todo", &["planner"]).await;
        let beta = w.card("beta", "Plan beta", "doing", &["planner"]).await;
        let secret = w.card("secret", "Secret plan", "ideas", &[]).await;
        let old = w.card("old", "Old plan", "todo", &["planner"]).await;
        let b = Self {
            w,
            alpha,
            secret,
            old,
        };
        let comment = WorkNodeKind::Comment;
        let entries = [
            (
                comment,
                "c1",
                "developer",
                &b.alpha,
                "first line here\nthe zymurgy line\nlast",
            ),
            (comment, "c2", "developer", &beta, "zymurgy opens this"),
            (
                comment,
                "c3",
                "developer",
                &b.secret,
                "zymurgy secret words",
            ),
            (comment, "c4", "developer", &b.old, "zymurgy stored away"),
            (comment, "m1", "zebrawriter", &b.alpha, "plain words"),
            (
                WorkNodeKind::Outcome,
                "o1",
                "builder",
                &beta,
                "done with the quokka",
            ),
        ];
        for (kind, key, author, card, body) in entries {
            b.write(kind, key, author, card, body).await;
        }
        let asked = NewQuestion {
            key: "q1".to_owned(),
            author: Author::new("planner").expect("author"),
            title: "Which quokka way".to_owned(),
            body: "say it".to_owned(),
            refs: Vec::new(),
            to: Vec::new(),
            terminal: None,
        };
        let (alpha, limits) = (b.id(&b.alpha), limits());
        let question = b.w.work.ask(&alpha, asked, &limits, &[]);
        let question = question.await.expect("question");
        let developer = Author::new("developer").expect("author");
        let answer = b.w.work.answer(&question, developer, "the quokka answer");
        answer.await.expect("answer");
        let node = b.w.work.node(&b.id(&b.old)).await.expect("old card");
        hylla_work::Board::new(&b.w.work, &b.w.settings)
            .archive(&node, &Author::new("developer").expect("author"), true)
            .await
            .expect("archive");
        b
    }

    fn id(&self, raw: &str) -> hylla_model::NodeId {
        crate::parse_node_id(raw).expect("id")
    }

    fn entry_id(&self, kind: WorkNodeKind, key: &str) -> String {
        self.w
            .work
            .id_for(kind, key)
            .expect("id")
            .as_str()
            .to_owned()
    }

    async fn write(&self, kind: WorkNodeKind, key: &str, author: &str, card: &str, body: &str) {
        self.w
            .work
            .entry_with_links(
                NewWorkNode {
                    kind,
                    key: key.to_owned(),
                    author: Author::new(author).expect("author"),
                    body: body.to_owned(),
                    to: Vec::new(),
                },
                &self.id(card),
                Vec::new(),
                EntryMeta::default(),
                ItemLinks::none(),
            )
            .await
            .expect("entry");
    }

    async fn get(&self, request: LinkCandidatesRequest) -> Result<LinkCandidates, LinksError> {
        link_candidates(&self.w.work, &self.w.settings, request).await
    }

    /// The page for `request` as it is sent.
    async fn sent(&self, request: LinkCandidatesRequest) -> Value {
        serde_json::to_value(self.get(request).await.expect("page")).expect("json")
    }

    /// The ids a page for `request` offers, sorted.
    async fn ids(&self, request: LinkCandidatesRequest) -> Vec<String> {
        let mut ids: Vec<String> = self
            .get(request)
            .await
            .expect("page")
            .items
            .into_iter()
            .map(|c| match c {
                LinkCandidate::Comment { id, .. } => id,
                other => panic!("not a comment: {other:?}"),
            })
            .collect();
        ids.sort();
        ids
    }

    fn comments(&self, keys: &[&str]) -> Vec<String> {
        let mut ids: Vec<String> = keys
            .iter()
            .map(|k| self.entry_id(WorkNodeKind::Comment, k))
            .collect();
        ids.sort();
        ids
    }
}

/// The item of `page` whose id is `id`.
fn item<'a>(page: &'a Value, id: &str) -> &'a Value {
    page["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|i| i["id"] == id)
        .unwrap_or_else(|| panic!("{id} not on {page}"))
}

#[tokio::test]
async fn a_rare_word_offers_each_entry_holding_it_once_with_its_card() {
    for format in BOARD_FORMATS {
        let b = Board::on(format).await;
        assert_eq!(
            b.ids(ask("zymurgy")).await,
            b.comments(&["c1", "c2"]),
            "{format:?}: no private card's, no archived card's"
        );
        let page = b.sent(ask("zymurgy")).await;
        let c1 = item(&page, &b.entry_id(WorkNodeKind::Comment, "c1"));
        assert_eq!(
            c1,
            &json!({
                "kind": "comment",
                "id": b.entry_id(WorkNodeKind::Comment, "c1"),
                "card_id": b.alpha,
                "entry": "comment",
                "author": "developer",
                "first_line": "first line here",
                "card_title": "Plan alpha",
                "matched_line": "the zymurgy line",
            }),
            "{format:?}"
        );
        let c2 = item(&page, &b.entry_id(WorkNodeKind::Comment, "c2"));
        assert!(
            c2.get("matched_line").is_none() && c2.get("card_archived").is_none(),
            "{format:?}: the first line holds the word, and the card is on the board: {c2}"
        );
        assert_eq!(c2["card_title"], "Plan beta");
        assert!(page.get("total").is_none(), "{format:?}: no total: {page}");
        assert!(page.get("next").is_none(), "{format:?}: one page: {page}");
        for item in page["items"].as_array().expect("items") {
            assert!(
                item.as_object()
                    .expect("object")
                    .values()
                    .all(|v| !v.is_null()),
                "{format:?}: never null: {item}"
            );
        }
    }
}

#[tokio::test]
async fn under_two_letters_is_refused_and_two_search() {
    for format in BOARD_FORMATS {
        let b = Board::on(format).await;
        // A last word still being typed is asked as a beginning, and one
        // letter begins nearly every word, so it is refused whatever comes
        // before it. So is an ask with no word of two characters or more,
        // however its words end: on the old format the index names every
        // line break for a lone `n`.
        for short in [
            "", "z", "  z", "  z  ", "x a", "-a", "zy z", "--", "  ", "x a ", "n t ",
        ] {
            assert!(
                matches!(b.get(ask(short)).await, Err(LinksError::NoCardChosen)),
                "{format:?} {short:?}"
            );
        }
        // Beside a longer word, a short one with a separator after it is
        // asked whole.
        for enough in ["ab", "x ab", "-ab", "zy ", "zy z ", "z zy ", "zy 2."] {
            assert!(b.get(ask(enough)).await.is_ok(), "{format:?} {enough:?}");
        }
        assert_eq!(
            b.ids(ask(" zy")).await,
            b.comments(&["c1", "c2"]),
            "{format:?}: two letters, a beginning"
        );
        let none = b.get(ask("qqnothingholdsthis")).await.expect("no refusal");
        assert_eq!(
            (none.items.len(), none.total, none.next),
            (0, None, None),
            "{format:?}"
        );
    }
}

/// A short last word is searched once a separator ends it: `part 2 ` asks
/// for two whole words, and `part 2` waits, since `2` there is a beginning.
#[tokio::test]
async fn a_short_last_word_is_searched_once_a_separator_ends_it() {
    for format in BOARD_FORMATS {
        let b = Board::on(format).await;
        let comment = WorkNodeKind::Comment;
        b.write(comment, "p1", "developer", &b.alpha, "see part 2 of it")
            .await;
        b.write(comment, "p2", "developer", &b.alpha, "part 20 is later")
            .await;
        assert_eq!(
            b.ids(ask("part 2 ")).await,
            b.comments(&["p1"]),
            "{format:?}: both whole words"
        );
        assert!(
            matches!(b.get(ask("part 2")).await, Err(LinksError::NoCardChosen)),
            "{format:?}: a one-digit beginning"
        );
        assert_eq!(
            b.ids(ask("part 20")).await,
            b.comments(&["p2"]),
            "{format:?}: a two-digit beginning"
        );
    }
}

#[tokio::test]
async fn archived_cards_and_one_column_filter_as_card_mode_does() {
    for format in BOARD_FORMATS {
        let b = Board::on(format).await;
        let archived = LinkCandidatesRequest {
            archived: true,
            ..ask("zymurgy")
        };
        assert_eq!(
            b.ids(archived.clone()).await,
            b.comments(&["c1", "c2", "c4"]),
            "{format:?}"
        );
        let page = b.sent(archived).await;
        let c4 = item(&page, &b.entry_id(WorkNodeKind::Comment, "c4"));
        assert_eq!(c4["card_archived"], true, "{format:?}: {c4}");
        assert_eq!(c4["card_id"], b.old.as_str());
        let doing = LinkCandidatesRequest {
            in_column: Some("doing".to_owned()),
            ..ask("zymurgy")
        };
        assert_eq!(b.ids(doing).await, b.comments(&["c2"]), "{format:?}");
        let nowhere = LinkCandidatesRequest {
            in_column: Some("nowhere".to_owned()),
            ..ask("zymurgy")
        };
        assert!(
            matches!(
                b.get(nowhere).await,
                Err(LinksError::NotAColumn { column }) if column == "nowhere"
            ),
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn a_private_cards_comments_are_offered_only_to_private_text() {
    for format in BOARD_FORMATS {
        let b = Board::on(format).await;
        let on_secret = LinkCandidatesRequest {
            card_id: Some(b.secret.clone()),
            ..ask("zymurgy")
        };
        assert_eq!(
            b.ids(on_secret).await,
            b.comments(&["c1", "c2", "c3"]),
            "{format:?}: writing on the private card, its own comment is offered"
        );
        let in_private = LinkCandidatesRequest {
            column: Some("ideas".to_owned()),
            ..ask("secret")
        };
        assert_eq!(b.ids(in_private).await, b.comments(&["c3"]), "{format:?}");
        assert_eq!(
            b.ids(ask("secret")).await,
            Vec::<String>::new(),
            "{format:?}"
        );
        let on_alpha = LinkCandidatesRequest {
            card_id: Some(b.alpha.clone()),
            ..ask("zymurgy")
        };
        assert_eq!(
            b.ids(on_alpha).await,
            b.comments(&["c1", "c2"]),
            "{format:?}: an entry on the card written on is offered"
        );
    }
}

#[tokio::test]
async fn questions_answers_and_outcomes_are_entries_too() {
    for format in BOARD_FORMATS {
        let b = Board::on(format).await;
        let page = b.sent(ask("quokka")).await;
        let mut found: Vec<(String, String)> = page["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|i| {
                (
                    i["entry"].as_str().expect("entry").to_owned(),
                    i["first_line"].as_str().expect("line").to_owned(),
                )
            })
            .collect();
        found.sort();
        assert_eq!(
            found,
            [
                ("answer".to_owned(), "the quokka answer".to_owned()),
                ("outcome".to_owned(), "done with the quokka".to_owned()),
                ("question".to_owned(), "Which quokka way".to_owned()),
            ],
            "{format:?}"
        );
        let question = item(&page, &b.entry_id(WorkNodeKind::Question, "q1"));
        assert_eq!(question["author"], "planner", "{format:?}");
        assert!(
            question.get("matched_line").is_none(),
            "{format:?}: no line of its body holds the word: {question}"
        );
    }
}

/// `matched_line` is left out when the match is in the line `first_line` was
/// made from, however that line renders; a question's `first_line` is its
/// title, so a match in its body gives the body line as written.
#[tokio::test]
async fn the_matched_line_is_left_out_when_first_line_was_made_from_it() {
    for format in BOARD_FORMATS {
        let b = Board::on(format).await;
        b.write(
            WorkNodeKind::Comment,
            "linked",
            "developer",
            &b.alpha.clone(),
            "see [the xylograph notes](https://example.com/notes) here\nlast",
        )
        .await;
        let alpha = b.id(&b.alpha);
        for (key, title, body) in [
            ("q-title", "A xylograph title", "say it"),
            (
                "q-body",
                "Plain title",
                "first\nthe [xylograph](https://example.com) body",
            ),
        ] {
            let asked = NewQuestion {
                key: key.to_owned(),
                author: Author::new("planner").expect("author"),
                title: title.to_owned(),
                body: body.to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            };
            let limits = limits();
            let question = b.w.work.ask(&alpha, asked, &limits, &[]);
            question.await.expect("question");
        }
        let page = b.sent(ask("xylograph")).await;
        let linked = item(&page, &b.entry_id(WorkNodeKind::Comment, "linked"));
        assert_eq!(
            linked["first_line"], "see the xylograph notes here",
            "{format:?}: {linked}"
        );
        assert!(
            linked.get("matched_line").is_none(),
            "{format:?}: the match is in the first line: {linked}"
        );
        let in_title = item(&page, &b.entry_id(WorkNodeKind::Question, "q-title"));
        assert!(
            in_title.get("matched_line").is_none(),
            "{format:?}: the match is in the title alone: {in_title}"
        );
        let in_body = item(&page, &b.entry_id(WorkNodeKind::Question, "q-body"));
        assert_eq!(
            (&in_body["first_line"], &in_body["matched_line"]),
            (
                &json!("Plain title"),
                &json!("the [xylograph](https://example.com) body")
            ),
            "{format:?}: {in_body}"
        );
    }
}

/// A word that begins a later line finds its entry, and that line is the
/// matched line.
#[tokio::test]
async fn a_word_at_the_start_of_a_later_line_is_offered_with_that_line() {
    for format in BOARD_FORMATS {
        let b = Board::on(format).await;
        b.write(
            WorkNodeKind::Comment,
            "two-lines",
            "developer",
            &b.alpha.clone(),
            "Done.\nPlan ready",
        )
        .await;
        let id = b.entry_id(WorkNodeKind::Comment, "two-lines");
        for typed in ["plan ", "pla", "ready pla"] {
            let page = b.sent(ask(typed)).await;
            let found = item(&page, &id);
            assert_eq!(
                (&found["first_line"], &found["matched_line"]),
                (&json!("Done."), &json!("Plan ready")),
                "{format:?} {typed:?}: {found}"
            );
        }
    }
}

#[tokio::test]
async fn a_match_is_on_entry_text_alone() {
    for format in BOARD_FORMATS {
        let b = Board::on(format).await;
        assert!(
            b.ids(ask("zebrawriter")).await.is_empty(),
            "{format:?}: a writer's name is no entry's text"
        );
        assert!(
            b.ids(ask("alpha")).await.is_empty(),
            "{format:?}: a card's title is no entry's text"
        );
        let card = kanban_card(&b.w.work, &b.old)
            .await
            .expect("card")
            .free_card
            .expect("on the board");
        let line = card.history.last().expect("the archive line");
        let word = line
            .body
            .split(|c: char| !c.is_alphanumeric())
            .max_by_key(|w| w.len())
            .expect("a word")
            .to_owned();
        let everything = LinkCandidatesRequest {
            archived: true,
            ..ask(&word)
        };
        assert!(
            !b.ids(everything).await.contains(&line.id),
            "{format:?}: the board-change line {:?} is never offered for {word:?}",
            line.body
        );
    }
}

#[tokio::test]
async fn fifty_five_matches_page_as_fifty_and_five_with_no_total() {
    for format in BOARD_FORMATS {
        let b = Board::on(format).await;
        for n in 0..55 {
            b.write(
                WorkNodeKind::Comment,
                &format!("w{n}"),
                "developer",
                &b.alpha.clone(),
                &format!("wombat number {n}"),
            )
            .await;
        }
        let first = b.get(ask("wombat")).await.expect("first");
        assert_eq!(
            (first.items.len(), first.total, first.next),
            (50, None, Some(50)),
            "{format:?}"
        );
        let second = b
            .get(LinkCandidatesRequest {
                cursor: Some(50),
                ..ask("wombat")
            })
            .await
            .expect("second");
        assert_eq!(
            (second.start, second.items.len(), second.total, second.next),
            (50, 5, None, None),
            "{format:?}"
        );
        let mut all: Vec<LinkCandidate> = first.items;
        all.extend(second.items);
        let mut ids: Vec<String> = all
            .iter()
            .map(|c| match c {
                LinkCandidate::Comment { id, .. } => id.clone(),
                other => panic!("{other:?}"),
            })
            .collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 55, "{format:?}: each once");
        let past = b
            .get(LinkCandidatesRequest {
                cursor: Some(55),
                ..ask("wombat")
            })
            .await;
        assert!(
            matches!(
                past,
                Err(LinksError::BadCursor {
                    cursor: 55,
                    total: 55
                })
            ),
            "{format:?}: {past:?}"
        );
        let sent = serde_json::to_value(
            b.get(LinkCandidatesRequest {
                cursor: Some(50),
                ..ask("wombat")
            })
            .await
            .expect("again"),
        )
        .expect("json");
        assert!(
            sent.get("total").is_none() && sent.get("next").is_none(),
            "{sent}"
        );
    }
}

#[tokio::test]
async fn every_other_list_still_sends_its_total_byte_for_byte() {
    for format in BOARD_FORMATS {
        let b = Board::on(format).await;
        let cards = LinkCandidatesRequest {
            mode: LinkMode::Card,
            in_column: Some("doing".to_owned()),
            ..ask("beta")
        };
        let page = b.get(cards).await.expect("cards");
        let beta = match &page.items[..] {
            [LinkCandidate::Card { id, .. }] => id.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            serde_json::to_string(&page).expect("json"),
            format!(
                r#"{{"mode":"card","items":[{{"kind":"card","id":"{beta}","title":"Plan beta","column":"doing","archived":false}}],"start":0,"total":1}}"#
            ),
            "{format:?}"
        );
        let one_card = LinkCandidatesRequest {
            in_card: Some(b.alpha.clone()),
            ..ask("first")
        };
        let page = b.get(one_card).await.expect("one card");
        let c1 = b.entry_id(WorkNodeKind::Comment, "c1");
        assert_eq!(
            serde_json::to_string(&page).expect("json"),
            format!(
                r#"{{"mode":"comment","items":[{{"kind":"comment","id":"{c1}","card_id":"{}","entry":"comment","author":"developer","first_line":"first line here"}}],"start":0,"total":1}}"#,
                b.alpha
            ),
            "{format:?}: one card's comments, as before"
        );
    }
}
