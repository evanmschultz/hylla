//! Delivery, replay and failed board reads on the queue's in-memory transport.
use super::{SENT_AGAIN, Session, env, open_work, refusal_code, settings_db};
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewWorkNode, ReceiptStage, WorkEdgeKind, WorkGraph, WorkNode,
    WorkNodeKind,
};
use serde_json::{Value, json};
const CARD: &str = "c-board";
const OTHER_CARD: &str = "c-other";
const TITLE: &str = "channel card";
/// The channel author, and the board's one default recipient.
const ASKER: &str = "orch";
/// Who the person's writes are written as.
const PERSON: &str = "developer";
/// A column every `settings.db` declares from its first migration.
const COLUMN: &str = "backlog";
fn author(name: &str) -> Author {
    Author::new(name).expect("author")
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

/// A card the channel author made for itself, addressed to no one.
async fn card(work: &WorkGraph, key: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: author(ASKER),
            title: TITLE.to_owned(),
            column: COLUMN.to_owned(),
            body: String::new(),
            to: Vec::new(),
        },
        &DeclaredColumns::new([COLUMN]).expect("columns"),
    )
    .await
    .expect("card")
}

/// A comment written straight into `work.db`, by anyone, to anyone.
async fn raw_comment(work: &WorkGraph, card: &str, key: &str, by: &str, to: &[&str]) -> WorkNode {
    let card = work.id_for(WorkNodeKind::Card, card).expect("card id");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: key.to_owned(),
            author: author(by),
            body: format!("{key} says"),
            to: names(to),
        },
        &[(WorkEdgeKind::On, card)],
    )
    .await
    .expect("comment")
}

async fn ask(work: &WorkGraph, key: &str, by: &str) -> WorkNode {
    let card = work.id_for(WorkNodeKind::Card, CARD).expect("card id");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Question,
            key: key.to_owned(),
            author: author(by),
            body: format!("{key}?"),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, card)],
    )
    .await
    .expect("question")
}

/// Every `(recipient, stage)` recorded on `item`, in the order written.
async fn receipts(work: &WorkGraph, item: &str) -> Vec<(String, ReceiptStage)> {
    let id = serde_json::from_value::<hylla_model::NodeId>(json!(item)).expect("item id");
    work.receipts_of(std::slice::from_ref(&id))
        .await
        .expect("receipts")
        .remove(&id)
        .unwrap_or_default()
        .into_iter()
        .map(|r| (r.to, r.stage))
        .collect()
}
fn assert_comment_event(event: &Value, item: &str, text: &str) {
    assert_eq!(event["meta"]["kind"], json!("comment"), "{event}");
    assert_eq!(event["meta"]["card_id"], json!(CARD), "{event}");
    assert_eq!(event["meta"]["item_id"], json!(item), "{event}");
    assert_eq!(event["meta"]["to"], json!(ASKER), "{event}");
    assert_eq!(
        event["content"],
        json!(format!("{PERSON} commented on {CARD} \"{TITLE}\":\n{text}")),
        "{event}"
    );
}

impl Session {
    /// Read through a ping response so even a missing notification ends the check.
    fn poll_notifications(&mut self) -> Vec<Value> {
        let id = self.next_id;
        self.next_id += 1;
        self.runtime.block_on(async {
            if let Some(watcher) = &mut self.watcher {
                watcher
                    .poll_peer(&mut self.pending, self.running.peer())
                    .await
                    .expect("poll");
            }
            self.client
                .send(&json!({"jsonrpc":"2.0", "id":id, "method":"ping"}))
                .await;
            let mut sent = Vec::new();
            loop {
                let line = self.client.line().await.expect("ping response");
                if line.get("id").is_some() {
                    assert_eq!(line["id"], id, "{line}");
                    assert!(line.get("result").is_some(), "{line}");
                    return sent;
                }
                sent.push(line);
            }
        })
    }

    fn call_with_events(&mut self, tool: &str, args: Value) -> (Value, Vec<Value>) {
        self.tick();
        (self.call(tool, args), self.events.drain(..).collect())
    }
}

async fn message(work: &WorkGraph, key: &str, text: &str) -> String {
    let card = work.id_for(WorkNodeKind::Card, CARD).expect("id");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: key.into(),
            author: author(PERSON),
            body: text.into(),
            to: names(&[ASKER]),
        },
        &[(WorkEdgeKind::On, card)],
    )
    .await
    .expect("message")
    .id
    .to_string()
}

#[test]
fn delivery_policy_archived_pending_restores_without_receipts() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let work = rt.block_on(open_work(dir));
    let original = rt.block_on(card(&work, CARD));
    let hidden = rt.block_on(raw_comment(
        &work,
        CARD,
        "archived-unreceived",
        PERSON,
        &[ASKER],
    ));
    let archived = rt
        .block_on(work.archive_card(&original, author(PERSON)))
        .expect("archive");
    rt.block_on(card(&work, OTHER_CARD));
    let control = rt.block_on(raw_comment(
        &work,
        OTHER_CARD,
        "visible-control",
        PERSON,
        &[ASKER],
    ));

    for _ in 0..2 {
        let mut serve = Session::as_agent(dir, ASKER);
        let (pending, events) = serve.call_with_events("hylla_board_pending", json!({}));
        assert!(
            events
                .iter()
                .all(|event| event["meta"]["item_id"] != hidden.id.to_string())
        );
        let items = pending["result"]["structuredContent"]["items"]
            .as_array()
            .expect("pending items");
        assert!(
            items
                .iter()
                .any(|item| item["item_id"] == control.id.to_string()),
            "{pending}"
        );
        assert!(
            !items
                .iter()
                .any(|item| item["item_id"] == hidden.id.to_string()),
            "archived item is not due: {pending}"
        );
        serve.close();
    }
    let head = rt.block_on(work.head()).expect("head");
    assert!(head.receipts_of(&hidden.id).expect("receipts").is_empty());
    rt.block_on(work.unarchive_card(&archived, author(PERSON)))
        .expect("restore");
    let mut serve = Session::as_agent(dir, ASKER);
    let (pending, _restored_events) = serve.call_with_events("hylla_board_pending", json!({}));
    assert!(
        pending["result"]["structuredContent"]["items"]
            .as_array()
            .expect("restored pending")
            .iter()
            .any(|item| item["item_id"] == hidden.id.to_string()),
        "{pending}"
    );
    serve.close();
}

#[test]
fn delivery_policy_live_skip_and_settings_only_restore() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let work = rt.block_on(open_work(dir));
    let original = rt.block_on(card(&work, CARD));
    rt.block_on(work.archive_card(&original, author(PERSON)))
        .expect("archive");
    rt.block_on(card(&work, OTHER_CARD));
    let hidden = rt.block_on(raw_comment(&work, CARD, "live-hidden", PERSON, &[ASKER]));
    let control = rt.block_on(raw_comment(
        &work,
        OTHER_CARD,
        "live-control",
        PERSON,
        &[ASKER],
    ));
    let mut serve = Session::as_agent(dir, ASKER);
    assert_eq!(
        serve.next_event()["meta"]["item_id"],
        control.id.to_string()
    );
    assert!(
        rt.block_on(work.head())
            .expect("head")
            .receipts_of(&hidden.id)
            .expect("receipts")
            .is_empty()
    );
    let db = rt.block_on(settings_db(dir));
    rt.block_on(db.setting_set(
        "board.delivery",
        &json!({"skip_states":[],"skip_columns":[]}),
    ))
    .expect("allow all without a work write");
    assert_eq!(serve.next_event()["meta"]["item_id"], hidden.id.to_string());
    serve.close();
}

#[test]
fn delivery_policy_column_excluded_prefix_keeps_pagination_and_move_restores() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let work = rt.block_on(open_work(dir));
    let hidden_card = rt.block_on(card(&work, CARD));
    rt.block_on(card(&work, OTHER_CARD));
    let columns = DeclaredColumns::new([COLUMN, "done"]).expect("columns");
    rt.block_on(work.move_card(&hidden_card, author(PERSON), "done", &columns))
        .expect("move");
    for index in 0..4 {
        rt.block_on(raw_comment(
            &work,
            CARD,
            &format!("a-hidden-{index}"),
            PERSON,
            &[ASKER],
        ));
    }
    let visible = rt.block_on(raw_comment(
        &work,
        OTHER_CARD,
        "z-visible",
        PERSON,
        &[ASKER],
    ));
    let db = rt.block_on(settings_db(dir));
    rt.block_on(db.setting_set(
        "board.delivery",
        &json!({"skip_states":[],"skip_columns":["done"]}),
    ))
    .expect("policy");
    let mut serve = Session::as_agent(dir, ASKER);
    let (pending, events) = serve.call_with_events("hylla_board_pending", json!({"limit":1}));
    assert!(
        events.len() == 1 && events[0]["meta"]["item_id"] == visible.id.as_str(),
        "only the visible item is due: {events:?}"
    );
    let output = &pending["result"]["structuredContent"];
    assert_eq!(
        output["items"].as_array().expect("items").len(),
        1,
        "{pending}"
    );
    assert_eq!(
        output["items"][0]["item_id"],
        visible.id.to_string(),
        "{pending}"
    );
    assert_eq!(output["truncated"], false, "{pending}");
    let hidden = rt.block_on(raw_comment(
        &work,
        CARD,
        "restore-column-item",
        PERSON,
        &[ASKER],
    ));
    let current = rt
        .block_on(work.head())
        .expect("head")
        .node(&hidden_card.id)
        .expect("current card");
    rt.block_on(work.move_card(&current, author(PERSON), COLUMN, &columns))
        .expect("restore column");
    let (pending, _restored_events) = serve.call_with_events("hylla_board_pending", json!({}));
    assert!(
        pending["result"]["structuredContent"]["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|item| item["item_id"] == hidden.id.to_string()),
        "{pending}"
    );
    serve.close();
}

#[test]
fn delivery_policy_waiting_uses_unaddressed_question_and_answer() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let work = rt.block_on(open_work(dir));
    rt.block_on(card(&work, CARD));
    rt.block_on(card(&work, OTHER_CARD));
    let question = rt.block_on(ask(&work, "unaddressed-question", PERSON));
    let hidden = rt.block_on(raw_comment(
        &work,
        CARD,
        "waiting-comment",
        PERSON,
        &[ASKER],
    ));
    let control = rt.block_on(raw_comment(
        &work,
        OTHER_CARD,
        "not-waiting-control",
        PERSON,
        &[ASKER],
    ));
    let db = rt.block_on(settings_db(dir));
    rt.block_on(db.setting_set(
        "board.delivery",
        &json!({"skip_states":["waiting"],"skip_columns":[]}),
    ))
    .expect("policy");
    let mut serve = Session::as_agent(dir, ASKER);
    assert_eq!(
        serve.next_event()["meta"]["item_id"],
        control.id.to_string()
    );
    let pending = serve.call("hylla_board_pending", json!({}));
    assert!(
        !pending["result"]["structuredContent"]["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|item| item["item_id"] == hidden.id.to_string()),
        "{pending}"
    );
    rt.block_on(work.create(
        NewWorkNode {
            kind: WorkNodeKind::Answer,
            key: "unaddressed-answer".into(),
            author: author(PERSON),
            body: "Answered".into(),
            to: vec![],
        },
        &[(WorkEdgeKind::Answers, question.id)],
    ))
    .expect("answer");
    assert_eq!(serve.next_event()["meta"]["item_id"], hidden.id.to_string());
    serve.close();
}

#[test]
fn live_delivery_during_delivered_only_replay() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let work = rt.block_on(open_work(dir));
    rt.block_on(card(&work, CARD));
    // One replay leaves the queue per scripted tick. No need to outrun a live process.
    const BACKLOG: usize = 6;
    for index in 0..BACKLOG {
        let item = rt.block_on(raw_comment(
            &work,
            CARD,
            &format!("replay-{index}"),
            PERSON,
            &[ASKER],
        ));
        rt.block_on(work.record_receipt(&item.id, &author(ASKER), ReceiptStage::Delivered))
            .expect("delivered fixture");
    }
    let mut serve = Session::as_agent(dir, ASKER);
    let first = serve.next_event();
    assert!(
        first["content"]
            .as_str()
            .expect("content")
            .contains(SENT_AGAIN)
    );

    let live = rt.block_on(raw_comment(
        &work,
        CARD,
        "live-during-replay",
        PERSON,
        &[ASKER],
    ));
    assert_eq!(
        serve.next_event()["meta"]["item_id"],
        live.id.as_str(),
        "live work takes the next tick"
    );
    for _ in 1..BACKLOG {
        let event = serve.next_event();
        assert!(
            event["content"]
                .as_str()
                .expect("content")
                .contains(SENT_AGAIN)
        );
    }
    serve.close();
}

#[test]
fn pending_inventory_and_batch_ack_work_over_memory_pipes() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let work = rt.block_on(open_work(dir));
    rt.block_on(card(&work, CARD));
    let mut ids = Vec::new();
    for index in 0..4 {
        ids.push(
            rt.block_on(raw_comment(
                &work,
                CARD,
                &format!("pending-wire-{index}"),
                PERSON,
                &[ASKER],
            ))
            .id
            .to_string(),
        );
    }
    let mut serve = Session::as_agent(dir, ASKER);
    for _ in 0..4 {
        serve.next_event();
    }
    for id in &ids {
        serve.await_delivered(id);
    }
    let pending = serve.call("hylla_board_pending", json!({"limit": 2}));
    let first = &pending["result"]["structuredContent"];
    assert_eq!(
        first.get("receipt_projection_warning"),
        Some(&Value::Null),
        "{pending}"
    );
    assert_eq!(first.get("total"), Some(&Value::Null), "{pending}");
    assert_eq!(first["truncated"], true, "{pending}");
    assert_eq!(first["items"].as_array().expect("items").len(), 2);
    assert!(
        first["items"]
            .as_array()
            .expect("items")
            .iter()
            .all(|item| item["delivered"] == true)
    );
    let page = serve.call(
        "hylla_board_pending",
        json!({"cursor": first["next_cursor"], "limit": 2}),
    );
    assert_eq!(
        page["result"]["structuredContent"]["items"]
            .as_array()
            .expect("page")
            .len(),
        2
    );
    let mut listed: Vec<_> = first["items"]
        .as_array()
        .expect("first page")
        .iter()
        .chain(
            page["result"]["structuredContent"]["items"]
                .as_array()
                .expect("second page"),
        )
        .map(|item| item["item_id"].as_str().expect("item id").to_owned())
        .collect();
    listed.sort();
    let mut expected = ids.clone();
    expected.sort();
    assert_eq!(listed, expected);
    let known = serve.call("hylla_board_pending", json!({"limit": 3}));
    assert_eq!(known["result"]["structuredContent"]["total"], 4, "{known}");
    assert_eq!(
        known["result"]["structuredContent"]["truncated"], true,
        "{known}"
    );
    let acked = serve.call(
        "hylla_card_ack_batch",
        json!({"items": ids.iter().map(|id|
        json!({"card_key": CARD, "item_id": id})).collect::<Vec<_>>()}),
    );
    assert_eq!(
        acked["result"]["structuredContent"]["items"]
            .as_array()
            .expect("ack results")
            .len(),
        4
    );
    let empty = serve.call("hylla_board_pending", json!({}));
    assert_eq!(empty["result"]["structuredContent"]["total"], 0, "{empty}");
    serve.close();
}
/// What is addressed to someone else, to no one, or written by the channel
/// author itself never goes out: the first event is the sentinel written
/// after all of them.
#[test]
fn what_is_not_addressed_to_the_author_or_is_its_own_never_goes_out() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let work = rt.block_on(open_work(dir));
    rt.block_on(card(&work, CARD));
    rt.block_on(raw_comment(&work, CARD, "a-builder", PERSON, &["builder"]));
    rt.block_on(raw_comment(&work, CARD, "b-no-one", PERSON, &[]));
    rt.block_on(raw_comment(&work, CARD, "c-own", ASKER, &[ASKER]));

    let mut serve = Session::as_agent(dir, ASKER);
    rt.block_on(raw_comment(
        &work,
        CARD,
        "d-builder-later",
        PERSON,
        &["builder"],
    ));
    let sentinel = rt.block_on(message(&work, "z-sentinel", "done"));
    assert_comment_event(&serve.next_event(), &sentinel, "done");
    let rest = serve.close();
    assert!(rest.is_empty(), "stray events: {rest:?}");
}

/// Items written while no session ran go out on the first poll, oldest
/// first. One the session never acknowledged is offered to the next session,
/// marked as sent again; one it acknowledged never is.
#[test]
fn waiting_items_arrive_on_the_first_poll_and_only_unacknowledged_ones_come_again() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let work = rt.block_on(open_work(dir));
    rt.block_on(card(&work, CARD));
    let read = rt.block_on(message(&work, "a-read", "first"));
    let unread = rt.block_on(message(&work, "b-unread", "second"));

    let mut serve = Session::as_agent(dir, ASKER);
    assert_comment_event(&serve.next_event(), &read, "first");
    assert_comment_event(&serve.next_event(), &unread, "second");
    serve.await_delivered(&unread);
    let acked = serve.ack(CARD, &read);
    assert_eq!(acked["written"], json!(true), "{acked}");
    let rest = serve.close();
    assert!(rest.is_empty(), "stray events: {rest:?}");

    let mut restarted = Session::as_agent(dir, ASKER);
    let again = restarted.next_event();
    assert_eq!(again["meta"]["item_id"], json!(unread), "{again}");
    assert_eq!(
        again["content"],
        json!(format!(
            "{PERSON} commented on {CARD} \"{TITLE}\": {SENT_AGAIN}\nsecond"
        )),
        "{again}"
    );
    let sentinel = rt.block_on(message(&work, "z-sentinel", "done"));
    assert_comment_event(&restarted.next_event(), &sentinel, "done");
    let rest = restarted.close();
    assert!(rest.is_empty(), "stray events: {rest:?}");
    assert_eq!(
        rt.block_on(receipts(&work, &read)),
        vec![
            (ASKER.to_owned(), ReceiptStage::Delivered),
            (ASKER.to_owned(), ReceiptStage::Received),
        ],
        "an acknowledged item was handed over again"
    );
}

/// The ack refuses, each by its own code and writing nothing: a serve with no
/// channel, an item that is not on the card named, an item not addressed to
/// the channel author, and, on a pinned serve, another card.
#[test]
fn the_ack_refuses_what_it_cannot_acknowledge() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let work = rt.block_on(open_work(dir));
    rt.block_on(card(&work, CARD));
    rt.block_on(card(&work, OTHER_CARD));
    let elsewhere = rt.block_on(raw_comment(
        &work,
        OTHER_CARD,
        "a-elsewhere",
        PERSON,
        &["builder"],
    ));
    let for_builder = rt.block_on(raw_comment(
        &work,
        CARD,
        "b-for-builder",
        PERSON,
        &["builder"],
    ));
    let mine = rt.block_on(raw_comment(&work, CARD, "c-mine", PERSON, &[ASKER]));

    let mut off = Session::open(dir, None);
    let refused = off.call(
        "hylla_card_ack",
        json!({"card_key": CARD, "item_id": mine.id.as_str()}),
    );
    assert_eq!(refusal_code(&refused), "board-channel-off", "{refused}");
    off.close();

    let mut serve = Session::as_agent(dir, ASKER);
    let event = serve.next_event();
    assert_eq!(
        event["meta"]["item_id"],
        json!(mine.id.to_string()),
        "{event}"
    );
    let refused = serve.call(
        "hylla_card_ack",
        json!({"card_key": CARD, "item_id": elsewhere.id.as_str()}),
    );
    assert_eq!(refusal_code(&refused), "item-not-on-card", "{refused}");
    let refused = serve.call(
        "hylla_card_ack",
        json!({"card_key": CARD, "item_id": for_builder.id.as_str()}),
    );
    assert_eq!(refusal_code(&refused), "not-addressed", "{refused}");
    serve.await_delivered(mine.id.as_str());
    serve.close();

    let mut pinned = Session::pinned(dir, CARD, "builder");
    let event = pinned.next_event();
    assert_eq!(
        event["meta"]["item_id"],
        json!(for_builder.id.to_string()),
        "{event}"
    );
    let refused = pinned.call(
        "hylla_card_ack",
        json!({"card_key": OTHER_CARD, "item_id": elsewhere.id.as_str()}),
    );
    assert_eq!(refusal_code(&refused), "card-outside-pin", "{refused}");

    pinned.close();

    for (item, want) in [
        (&elsewhere, vec![]),
        (
            &for_builder,
            vec![("builder".to_owned(), ReceiptStage::Delivered)],
        ),
        (&mine, vec![(ASKER.to_owned(), ReceiptStage::Delivered)]),
    ] {
        assert_eq!(
            rt.block_on(receipts(&work, item.id.as_str())),
            want,
            "a refused ack wrote on {}",
            item.id
        );
    }
}

/// A serve pinned to one card receives only that card's items, even ones
/// addressed to its agent on another card.
#[test]
fn a_pinned_serve_receives_only_its_own_cards_items() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let work = rt.block_on(open_work(dir));
    rt.block_on(card(&work, CARD));
    rt.block_on(card(&work, OTHER_CARD));
    rt.block_on(raw_comment(
        &work,
        OTHER_CARD,
        "a-other",
        PERSON,
        &["builder"],
    ));
    let own = rt.block_on(raw_comment(&work, CARD, "b-own", PERSON, &["builder"]));

    let mut serve = Session::pinned(dir, CARD, "builder");
    let event = serve.next_event();
    assert_eq!(
        event["meta"]["item_id"],
        json!(own.id.to_string()),
        "{event}"
    );
    rt.block_on(raw_comment(
        &work,
        OTHER_CARD,
        "c-other-later",
        PERSON,
        &["builder"],
    ));
    let sentinel = rt.block_on(raw_comment(&work, CARD, "z-sentinel", PERSON, &["builder"]));
    let event = serve.next_event();
    assert_eq!(
        event["meta"]["item_id"],
        json!(sentinel.id.to_string()),
        "{event}"
    );
    let rest = serve.close();
    assert!(rest.is_empty(), "stray events: {rest:?}");
}
/// A comment whose label the board cannot check, because its entry-label declarations do not
/// read, names that read: the label is checked on its own path, apart from the board's other
/// declarations.
#[test]
fn a_bad_entry_label_row_is_named_when_a_comment_is_labelled() {
    a_failed_read_is_named(
        Unreadable::Row("board_entry_labels"),
        "hylla_card_comment",
        json!({"card_key": CARD, "author": ASKER, "body": "b", "label": "finding"}),
        READING_ENTRY_LABELS,
    );
}

/// A bad `board.aliases` row fails the board read with words that name the board's names and
/// aliases, never its columns. The tool list reads no aliases, so it still answers.
#[test]
fn a_bad_aliases_row_is_named_as_the_read_that_failed() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let mut serve = Session::open(dir, None);
    rt.block_on(
        rt.block_on(settings_db(dir))
            .setting_set(hylla_settings::BOARD_ALIASES_KEY, &json!({"aliases": 42})),
    )
    .expect("a malformed declaration");

    let listed = serve.request("tools/list", json!({}));
    assert!(listed["result"]["tools"].is_array(), "{listed}");

    let got = serve.call("hylla_board_get", json!({}));
    let message = the_read_named(&got, "hylla_board_get", READING_NAMES);
    assert!(!message.contains("column"), "{message}");
    assert_eq!(message.matches("board.aliases").count(), 1, "{message}");
    serve.close();
}

/// What each `settings.db` read a board tool makes is called when it fails.
const READING_NAMES: &str = "reading the board's session names and aliases";
const READING_RECIPIENTS: &str = "reading the board's default recipients";
const READING_COLUMNS: &str = "reading the board's columns";
const READING_CARD_KINDS: &str = "reading the board's card kinds";
const READING_ENTRY_LABELS: &str = "reading the board's entry labels";
const READING_COLOURS: &str = "reading the board's colours";
const READING_ARCHIVED_LANE: &str = "reading whether the board shows its archived cards";
const READING_ATTACHMENT_LIMITS: &str = "reading the attachment size limit";
const READING_OPEN_PROJECT: &str = "reading the project the desktop has open";
const FINDING_MENTION: &str = "finding the id a mention names";
const USING_DECLARATIONS: &str = "using the board's declarations";
const READS: [&str; 11] = [
    READING_NAMES,
    READING_RECIPIENTS,
    READING_COLUMNS,
    READING_CARD_KINDS,
    READING_ENTRY_LABELS,
    READING_COLOURS,
    READING_ARCHIVED_LANE,
    READING_ATTACHMENT_LIMITS,
    READING_OPEN_PROJECT,
    FINDING_MENTION,
    USING_DECLARATIONS,
];

/// `got`'s failure message, which must name `what` as the read `tool` failed, once, and no other
/// read.
fn the_read_named<'a>(got: &'a Value, tool: &str, what: &str) -> &'a str {
    let message = got["error"]["message"]
        .as_str()
        .unwrap_or_else(|| panic!("not a failure: {got}"));
    assert!(
        message.starts_with(&format!("`{tool}` failed {what}: ")),
        "{message}"
    );
    for read in READS {
        assert_eq!(
            message.matches(read).count(),
            usize::from(read == what),
            "only {what:?}, once: {message}"
        );
    }
    message
}

/// How a test makes one `settings.db` read fail, as any other writer of the file could.
enum Unreadable {
    /// A declaration row no reader accepts.
    Setting(&'static str, Value),
    /// A row of one of the board's own tables whose position is not a number.
    Row(&'static str),
}

/// A board tool whose one `settings.db` read is made to fail names that read, once, and no other.
/// The session, its card and a small file to attach are in place first, so every earlier read
/// of the call succeeds; a `paths` argument is set to that file.
fn a_failed_read_is_named(unreadable: Unreadable, tool: &str, arguments: Value, what: &str) {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let work = rt.block_on(open_work(dir));
    rt.block_on(card(&work, CARD));
    let db = rt.block_on(settings_db(dir));
    rt.block_on(db.seed_default_attachment_limits())
        .expect("attachment limit");
    // Beside the data folder, never in it: Hylla attaches nothing from its own data folder.
    let files = tempfile::tempdir().expect("attachments");
    let file = files.path().join("note.txt");
    std::fs::write(&file, "a note").expect("a file to attach");
    let mut arguments = arguments;
    if arguments.get("paths").is_some() {
        arguments["paths"] = json!([file.to_str().expect("utf8")]);
    }
    let mut serve = Session::open(dir, None);
    match unreadable {
        Unreadable::Setting(key, value) => rt
            .block_on(db.setting_set(key, &value))
            .expect("a malformed declaration"),
        Unreadable::Row(table) => {
            assert_eq!(
                hylla_test_support::sqlite_fault::damage_with(
                    &dir.join("settings.db"),
                    &format!(
                        "INSERT INTO {table} (name, position) VALUES ('unreadable', 'not a number')"
                    )
                ),
                1
            );
        }
    }

    let got = serve.call(tool, arguments);
    the_read_named(&got, tool, what);
    serve.close();
}

#[test]
fn a_bad_recipients_row_is_named_when_a_comment_is_addressed() {
    a_failed_read_is_named(
        Unreadable::Setting("board.recipients", json!({"default": 42})),
        "hylla_card_comment",
        json!({"card_key": CARD, "author": ASKER, "body": "b", "to": ["planner"]}),
        READING_RECIPIENTS,
    );
}

#[test]
fn a_bad_column_row_is_named_by_the_declarations_read() {
    a_failed_read_is_named(
        Unreadable::Row("workflow_board_columns"),
        "hylla_board_columns",
        json!({}),
        READING_COLUMNS,
    );
}

#[test]
fn a_bad_card_kind_row_is_named_by_the_declarations_read() {
    a_failed_read_is_named(
        Unreadable::Row("board_card_kinds"),
        "hylla_board_columns",
        json!({}),
        READING_CARD_KINDS,
    );
}

#[test]
fn a_bad_entry_label_row_is_named_by_the_declarations_read() {
    a_failed_read_is_named(
        Unreadable::Row("board_entry_labels"),
        "hylla_board_columns",
        json!({}),
        READING_ENTRY_LABELS,
    );
}

#[test]
fn a_bad_colour_row_is_named_by_the_declarations_read() {
    a_failed_read_is_named(
        Unreadable::Row("board_colours"),
        "hylla_board_columns",
        json!({}),
        READING_COLOURS,
    );
}

#[test]
fn a_bad_archived_lane_row_is_named_by_the_declarations_read() {
    a_failed_read_is_named(
        Unreadable::Setting("board.archived_lane", json!({"shown": 42})),
        "hylla_board_columns",
        json!({}),
        READING_ARCHIVED_LANE,
    );
}

#[test]
fn a_bad_attachment_limit_row_is_named_when_a_file_is_attached() {
    a_failed_read_is_named(
        Unreadable::Setting("board.attachment_limits", json!({"max_bytes": 0})),
        "hylla_card_attach",
        json!({"card_key": CARD, "author": ASKER, "paths": []}),
        READING_ATTACHMENT_LIMITS,
    );
}

#[test]
fn a_bad_open_project_row_is_named_when_a_file_is_attached() {
    a_failed_read_is_named(
        Unreadable::Setting("board.open_project", json!({"project": 42})),
        "hylla_card_attach",
        json!({"card_key": CARD, "author": ASKER, "paths": []}),
        READING_OPEN_PROJECT,
    );
}

#[test]
fn a_bad_recipients_row_is_named_when_a_mention_needs_an_id() {
    a_failed_read_is_named(
        Unreadable::Setting("board.recipients", json!({"default": 42})),
        "hylla_card_comment",
        json!({
            "card_key": CARD, "author": ASKER, "body": "see [them](./ref/p)",
            "links": [{"key": "p", "target": {"kind": "person", "name": "nobody-yet"}}],
        }),
        FINDING_MENTION,
    );
}

#[test]
fn a_bad_card_kind_row_is_named_when_a_card_is_styled() {
    a_failed_read_is_named(
        Unreadable::Row("board_card_kinds"),
        "hylla_card_style",
        json!({"card_key": CARD, "author": ASKER, "kind": "bug"}),
        USING_DECLARATIONS,
    );
}

#[test]
fn a_comment_the_person_sends_reaches_the_session_once_and_its_ack_is_recorded() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let work = rt.block_on(open_work(dir));
    rt.block_on(card(&work, CARD));
    let mut serve = Session::as_agent(dir, ASKER);
    let init = &serve.client.init;
    assert_eq!(
        init["capabilities"]["experimental"]["claude/channel"],
        json!({})
    );
    let instructions = init["instructions"].as_str().expect("instructions");
    for word in ["card", "comment", "answer", "follow_up", "hylla_card_ack"] {
        assert!(instructions.contains(word), "{word}: {instructions}");
    }
    let said = rt.block_on(message(&work, "c-said", "Look at the login page."));
    assert_comment_event(&serve.next_event(), &said, "Look at the login page.");
    let first = serve.ack(CARD, &said);
    assert_eq!(first["written"], true);
    assert_eq!(first["recipient"], ASKER);
    let again = serve.ack(CARD, &said);
    assert_eq!(again["written"], false);
    assert_eq!(again["receipt_id"], first["receipt_id"]);
    assert_eq!(again["at"], first["at"]);
    assert_eq!(
        rt.block_on(receipts(&work, &said)),
        vec![
            (ASKER.to_owned(), ReceiptStage::Delivered),
            (ASKER.to_owned(), ReceiptStage::Received)
        ]
    );
    let sentinel = rt.block_on(message(&work, "last", "done"));
    assert_comment_event(&serve.next_event(), &sentinel, "done");
    assert!(serve.close().is_empty());
}

#[test]
fn with_the_channel_off_nothing_is_declared_or_sent() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let work = rt.block_on(open_work(dir));
    rt.block_on(card(&work, CARD));
    let mut serve = Session::open(dir, None);
    let init = &serve.client.init;
    assert!(init["capabilities"].get("experimental").is_none());
    assert!(init["capabilities"]["tools"].get("listChanged").is_none());
    assert!(init.get("instructions").is_none());
    let item = rt.block_on(message(&work, "c-said", "hello"));
    assert_eq!(serve.poll_notifications(), Vec::<Value>::new());
    serve.ok("hylla_board_get", json!({}));
    assert!(serve.close().is_empty());

    // The same message is due as soon as a channel is enabled.
    let mut enabled = Session::as_agent(dir, ASKER);
    let sent = enabled.poll_notifications();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["method"], "notifications/claude/channel");
    assert_comment_event(&sent[0]["params"], &item, "hello");
    assert!(enabled.close().is_empty());
}

#[test]
fn a_card_and_an_answer_the_person_sends_arrive_as_their_own_kinds() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let work = rt.block_on(open_work(dir));
    rt.block_on(card(&work, CARD));
    let question = rt.block_on(ask(&work, "q-which", ASKER));
    let mut serve = Session::as_agent(dir, ASKER);
    let made = rt
        .block_on(work.create_card(
            NewCard {
                key: "k-new".into(),
                author: author(PERSON),
                title: "Fix the login".into(),
                body: "It loops.".into(),
                column: COLUMN.into(),
                to: names(&[ASKER]),
            },
            &DeclaredColumns::new([COLUMN]).expect("columns"),
        ))
        .expect("card");
    let event = serve.next_event();
    assert_eq!(event["meta"]["kind"], "card");
    assert_eq!(event["meta"]["card_id"], "k-new");
    assert_eq!(event["meta"]["item_id"], made.id.as_str());
    assert_eq!(
        event["content"],
        format!("{PERSON} made card k-new: Fix the login\nIt loops.")
    );
    let answer = rt
        .block_on(work.answer(&question, author(PERSON), "The second one."))
        .expect("answer");
    let event = serve.next_event();
    assert_eq!(event["meta"]["kind"], "answer");
    assert_eq!(event["meta"]["card_id"], CARD);
    assert_eq!(event["meta"]["item_id"], answer.id.as_str());
    assert_eq!(event["meta"]["question_id"], question.id.as_str());
    assert_eq!(event["meta"]["to"], ASKER);
    assert_eq!(
        event["content"],
        format!("{PERSON} answered: q-which?\nThe second one.")
    );
    assert!(serve.close().is_empty());
}

#[test]
fn two_sessions_each_get_what_names_them_and_an_old_name_reaches_its_session() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let work = rt.block_on(open_work(dir));
    rt.block_on(card(&work, CARD));
    let old = rt.block_on(raw_comment(&work, CARD, "c-old", PERSON, &["hylla-main"]));
    let mut orch = Session::as_agent(dir, ASKER);
    let mut planner = Session::as_agent(dir, "planner");
    assert_eq!(orch.next_event()["meta"]["item_id"], old.id.as_str());
    assert_eq!(orch.ack(CARD, old.id.as_str())["written"], true);
    assert_eq!(
        rt.block_on(receipts(&work, old.id.as_str())).last(),
        Some(&(ASKER.to_owned(), ReceiptStage::Received))
    );
    let reply = super::ok(
        dir,
        "hylla_card_comment",
        json!({"author":"planner","card_key":CARD,"body":"Over to you.","to":["orchestrator"]}),
    );
    let event = orch.next_event();
    assert_eq!(event["meta"]["item_id"], reply["node_id"]);
    assert_eq!(event["meta"]["to"], ASKER);
    let made = orch.ok("hylla_card_create",json!({"author":ASKER,"card_id":"c-for-planner","title":"For the planner","body":"Plan this.","column":COLUMN,"to":["planner"]}));
    let event = planner.next_event();
    assert_eq!(event["meta"]["kind"], "card");
    assert_eq!(event["meta"]["item_id"], made["node_id"]);
    assert_eq!(event["meta"]["to"], "planner");
    let sentinel = rt.block_on(message(&work, "last", "done"));
    assert_comment_event(&orch.next_event(), &sentinel, "done");
    let last = rt.block_on(raw_comment(
        &work,
        "c-for-planner",
        "z-planner",
        PERSON,
        &["planner"],
    ));
    assert_eq!(planner.next_event()["meta"]["item_id"], last.id.as_str());
    assert!(orch.close().is_empty());
    assert!(planner.close().is_empty());
}

#[test]
fn a_change_the_person_makes_to_the_columns_refreshes_the_tool_list() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let work = rt.block_on(open_work(dir));
    rt.block_on(card(&work, CARD));
    let mut serve = Session::as_agent(dir, ASKER);
    assert_eq!(
        serve.client.init["capabilities"]["tools"]["listChanged"],
        true
    );
    let describe = |serve: &mut Session, name: &str| {
        let listed = serve.request("tools/list", json!({}));
        listed["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .find(|tool| tool["name"] == name)
            .expect("listed")["description"]
            .as_str()
            .expect("description")
            .to_owned()
    };
    let before = describe(&mut serve, "hylla_card_move");
    assert!(before.contains(COLUMN) && !before.contains("(review)"));
    let settings = rt.block_on(settings_db(dir));
    rt.block_on(hylla_work::Board::new(&work, &settings).change_column(
        &hylla_work::ColumnChange::Add {
            name: "review".into(),
            label: Some("Ready for review".into()),
        },
        &author(PERSON),
    ))
    .expect("add");
    let sent = serve.poll_notifications();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["method"], "notifications/tools/list_changed");
    assert!(sent[0].get("id").is_none());
    for tool in ["hylla_card_move", "hylla_card_create", "hylla_board_get"] {
        let text = describe(&mut serve, tool);
        assert!(text.contains("Ready for review (review)"), "{tool}: {text}");
    }
    let last = rt.block_on(message(&work, "last", "done"));
    let sent = serve.poll_notifications();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_comment_event(&sent[0]["params"], &last, "done");
    assert!(serve.close().is_empty());
}

#[test]
fn what_a_session_and_the_person_write_stores_each_writers_id() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let db = rt.block_on(settings_db(dir));
    let work = rt.block_on(open_work(dir)).with_author_ids(db.clone());
    rt.block_on(card(&work, CARD));
    let mut serve = Session::as_agent(dir, ASKER);
    let orch = rt
        .block_on(db.board_identity(ASKER))
        .expect("read")
        .expect("bound")
        .uuid;
    let said = serve.ok(
        "hylla_card_comment",
        json!({"card_key":CARD,"author":ASKER,"body":"on it","to":[PERSON]}),
    );
    let id = serde_json::from_value(said["node_id"].clone()).expect("id");
    let row = rt.block_on(work.node(&id)).expect("comment");
    assert_eq!(row.author.as_str(), ASKER);
    assert_eq!(row.author.id(), Some(orch.as_str()));
    let from_person = rt.block_on(message(&work, "person", "thanks"));
    assert_comment_event(&serve.next_event(), &from_person, "thanks");
    let id = serde_json::from_value(json!(from_person)).expect("id");
    let person = rt.block_on(work.node(&id)).expect("comment").author;
    assert_ne!(person.id().expect("id"), orch);
    let receipts = rt
        .block_on(work.receipts_of(std::slice::from_ref(&id)))
        .expect("receipts");
    let receipt = rt
        .block_on(work.node(&receipts[&id][0].id))
        .expect("receipt");
    assert_eq!(receipt.author.id(), Some(orch.as_str()));
    serve.close();
}

#[test]
fn a_second_serve_on_a_connected_name_is_refused_naming_the_live_one() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let settings = rt.block_on(settings_db(dir));
    let live = Session::as_agent(dir, ASKER);
    for asked in [ASKER, "hylla-main"] {
        let name = rt
            .block_on(crate::board_channel::board_name(&settings, &author(asked)))
            .expect("alias");
        let refused = rt
            .block_on(hylla_settings::claim_living_board_name(
                &settings,
                &dir.join("board-sessions"),
                asked,
                name.author.as_str(),
            ))
            .expect_err("already connected")
            .to_string();
        assert!(
            refused.contains("--board-channel orch is already connected"),
            "{refused}"
        );
        assert!(
            refused.contains(&format!("pid {}", std::process::id())),
            "{refused}"
        );
        assert!(refused.contains("Close that session first"), "{refused}");
    }
    Session::as_agent(dir, "planner").close();
    live.close();
    Session::as_agent(dir, ASKER).close();
}

#[test]
fn a_malformed_row_is_named_in_the_serve_log_and_not_in_the_reply() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let work = rt.block_on(open_work(dir));
    let bad = rt.block_on(card(&work, CARD));
    let mut serve = Session::open(dir, None);
    assert_eq!(
        hylla_test_support::sqlite_fault::damage_with(
            &dir.join("work.db"),
            &format!(
                "UPDATE nodes SET content = 'not a payload' WHERE kind = '{}'",
                WorkNodeKind::Card.as_str()
            )
        ),
        1
    );
    let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let reply = tracing::subscriber::with_default(super::Errors(errors.clone()), || {
        serve.call("hylla_board_get", json!({}))
    });
    assert_eq!(reply["error"]["code"], -32603);
    assert_eq!(
        reply["error"]["data"]["hylla_error"],
        "read-cannot-complete"
    );
    assert!(!reply.to_string().contains(bad.id.as_str()));
    assert!(
        errors
            .lock()
            .expect("log")
            .iter()
            .any(|line| line.contains(bad.id.as_str()))
    );
    serve.close();
}

#[test]
fn a_serve_whose_settings_db_fails_says_why_in_one_plain_line() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let mut serve = Session::as_agent(dir, ASKER);
    serve.ok("hylla_board_get", json!({}));
    super::on_settings(dir, async |db| {
        db.setting_set(hylla_settings::BOARD_ALIASES_KEY, &json!({"aliases":42}))
            .await
            .expect("bad aliases")
    });
    let error = serve.try_tick().expect_err("broken settings").to_string();
    check_error(
        &error,
        "board channel could not read settings.db",
        "settings `board.aliases`",
    );
    serve.close();
}

fn check_error(error: &str, what: &str, cause: &str) {
    assert_eq!(error.lines().count(), 1);
    assert!(error.contains(what), "{error}");
    assert_eq!(error.matches(cause).count(), 1, "{error}");
    assert!(error.ends_with("reconnect (/mcp)"), "{error}");
    assert!(!error.contains("::") && !error.contains('<'), "{error}");
}

#[test]
fn a_serve_whose_work_db_fails_says_why_in_one_plain_line() {
    let fixture = env();
    let dir = fixture.data_dir.as_path();
    let rt = super::runtime();
    let work = rt.block_on(open_work(dir));
    rt.block_on(card(&work, CARD));
    let held = rt.block_on(message(&work, "held", "first"));
    let mut serve = Session::as_agent(dir, ASKER);
    assert_comment_event(&serve.next_event(), &held, "first");
    assert_eq!(
        hylla_test_support::sqlite_fault::damage_with(
            &dir.join("work.db"),
            &format!(
                "UPDATE nodes SET content = 'not a payload' WHERE kind = '{}'",
                WorkNodeKind::Comment.as_str()
            )
        ),
        1
    );
    rt.block_on(message(&work, "again", "next"));
    let error = serve.try_tick().expect_err("broken work").to_string();
    check_error(
        &error,
        "board channel could not use work.db",
        "is not a well-formed work row",
    );
    serve.close();
}
