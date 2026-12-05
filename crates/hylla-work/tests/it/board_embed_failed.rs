//! The failed list and its retry over a real board file: a failed piece is
//! listed, counted or put back only when its card is one the caller may
//! read. Each hidden case has a public twin that is listed.

use crate::board_embed_rig as rig;

use hylla_model::NodeId;
use hylla_settings::{SettingsChangeSet, SettingsDecision};
use hylla_test_support::rows::open_sql;
use hylla_work::board_embed::{
    FailedPage, FailedPiece, FailedPieceKind, board_embed_failed, board_embed_retry,
};
use hylla_work::settings_request::DECIDED_EVENT;
use hylla_work::{AskedChange, DeclaredColumns, NewCard, NewQuestion, WorkLimits, WorkNodeKind};
use rig::{Rig, START_MS, limits, orch};

const REASON: &str = "the provider refused this request (status 400)";

async fn list(rig: &Rig) -> FailedPage {
    board_embed_failed(&rig.work, &rig.settings, None, None)
        .await
        .expect("list")
}

fn keys(page: &FailedPage) -> Vec<(String, FailedPieceKind)> {
    page.pieces
        .iter()
        .map(|piece| (piece.card_key.clone(), piece.kind))
        .collect()
}

fn state(rig: &Rig, id: &NodeId) -> (String, i64) {
    let row = rig.queue_row(id).expect("queued");
    (row.state, row.tries)
}

fn failed() -> (String, i64) {
    ("failed".to_owned(), i64::from(limits().max_tries))
}

fn waiting() -> (String, i64) {
    ("waiting".to_owned(), 0)
}

#[tokio::test]
async fn a_failed_comment_lists_its_card_key() {
    let rig = Rig::plain(true).await;
    let card = rig.card("k1", "todo", "t", "words").await;
    let comment = rig
        .entry(WorkNodeKind::Comment, "k1-c", &card.id, "a comment")
        .await;
    rig.mark_failed(&comment.id, REASON, START_MS);
    rig.mark_failed(&card.id, REASON, START_MS + 1);

    let page = list(&rig).await;

    assert_eq!(
        page.pieces,
        [
            FailedPiece {
                node: comment.id.clone(),
                kind: FailedPieceKind::Comment,
                card_key: "k1".to_owned(),
                reason: Some(REASON.to_owned()),
                tries: limits().max_tries,
                failed_at_ms: START_MS,
            },
            FailedPiece {
                node: card.id.clone(),
                kind: FailedPieceKind::Card,
                card_key: "k1".to_owned(),
                reason: Some(REASON.to_owned()),
                tries: limits().max_tries,
                failed_at_ms: START_MS + 1,
            },
        ]
    );
    let first = board_embed_failed(&rig.work, &rig.settings, None, Some(1))
        .await
        .expect("list");
    assert_eq!(keys(&first), [("k1".to_owned(), FailedPieceKind::Comment)]);
}

#[tokio::test]
async fn a_failed_piece_on_a_private_card_is_neither_listed_nor_counted() {
    let rig = Rig::plain(true).await;
    let open = rig.card("open", "todo", "t", "words").await;
    let secret = rig.card("hidden", "secret", "t", "words").await;
    let note = rig
        .entry(WorkNodeKind::Comment, "hidden-c", &secret.id, "a comment")
        .await;
    for id in [&open.id, &secret.id, &note.id] {
        rig.mark_failed(id, REASON, START_MS);
    }

    let page = list(&rig).await;
    let of_secret = board_embed_failed(&rig.work, &rig.settings, Some(&secret.id), None)
        .await
        .expect("list");
    let put_back = board_embed_retry(&rig.work, &rig.settings, Some(&secret.id))
        .await
        .expect("retry");

    assert_eq!(keys(&page), [("open".to_owned(), FailedPieceKind::Card)]);
    assert!(of_secret.pieces.is_empty(), "{of_secret:?}");
    assert_eq!(put_back, 0);
    assert_eq!(state(&rig, &secret.id), failed());
    assert_eq!(state(&rig, &note.id), failed());
}

#[tokio::test]
async fn a_failed_piece_on_a_card_in_an_undeclared_column_is_neither_listed_nor_counted() {
    let rig = Rig::plain(true).await;
    let open = rig.card("open", "todo", "t", "words").await;
    let wider = DeclaredColumns::new(["todo", "doing", "secret", "gone"]).expect("columns");
    let lost = rig
        .work
        .create_card(
            NewCard {
                key: "lost".to_owned(),
                author: orch(),
                title: "t".to_owned(),
                column: "gone".to_owned(),
                body: "words".to_owned(),
                to: Vec::new(),
            },
            &wider,
        )
        .await
        .expect("a card in a column the settings do not declare");
    let note = rig
        .entry(WorkNodeKind::Comment, "lost-c", &lost.id, "a comment")
        .await;
    for id in [&open.id, &lost.id, &note.id] {
        rig.mark_failed(id, REASON, START_MS);
    }

    let page = list(&rig).await;
    let put_back = board_embed_retry(&rig.work, &rig.settings, None)
        .await
        .expect("retry");

    assert_eq!(keys(&page), [("open".to_owned(), FailedPieceKind::Card)]);
    assert_eq!(put_back, 1, "the public twin only");
    assert_eq!(state(&rig, &open.id), waiting());
    assert_eq!(state(&rig, &lost.id), failed());
    assert_eq!(state(&rig, &note.id), failed());
}

/// A settings request on `card`, not decided.
async fn request_on(rig: &Rig, card: &NodeId, key: &str) -> (NodeId, SettingsChangeSet) {
    let copy = rig.settings.scratch_copy().await.expect("copy");
    copy.db()
        .setting_set("probe.board_embed", &serde_json::json!(true))
        .await
        .expect("write the copy");
    let changes = copy.changes().await.expect("compare");
    let limits = WorkLimits::resolve(&rig.host).expect("limits");
    let question = rig
        .work
        .ask_settings(
            card,
            NewQuestion {
                key: format!("{key}-q"),
                author: orch(),
                title: "Approve changing Probe?".to_owned(),
                body: "One setting.".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            AskedChange {
                reason: None,
                calls: Vec::new(),
                changes: changes.clone(),
            },
            &limits,
        )
        .await
        .expect("ask");
    (question.id, changes)
}

/// A card in `todo` whose settings request is decided into `into`, the
/// move not yet written.
async fn decided_into(rig: &Rig, key: &str, into: &str) -> NodeId {
    let card = rig.card(key, "todo", "t", "words").await;
    let (question, changes) = request_on(rig, &card.id, key).await;
    let event = rig
        .settings
        .vocab_event_get(DECIDED_EVENT)
        .await
        .expect("read")
        .expect("seeded");
    rig.settings
        .vocab_event_declare(&event.name, &event.scope, Some(into))
        .await
        .expect("declare its column");
    rig.settings
        .settings_request_decide(question.as_str(), SettingsDecision::Approve, &changes)
        .await
        .expect("decision recorded");
    card.id
}

#[tokio::test]
async fn a_card_decided_into_a_private_column_is_withheld() {
    let rig = Rig::plain(true).await;
    let card = decided_into(&rig, "c", "secret").await;
    rig.mark_failed(&card, REASON, START_MS);
    assert_eq!(
        rig.work.node(&card).await.expect("card").column.as_deref(),
        Some("todo"),
        "control: the move is still unwritten"
    );

    let page = list(&rig).await;
    let put_back = board_embed_retry(&rig.work, &rig.settings, None)
        .await
        .expect("retry");

    assert!(page.pieces.is_empty(), "{page:?}");
    assert_eq!(put_back, 0);
    assert_eq!(state(&rig, &card), failed());

    let twin = Rig::plain(true).await;
    let card = decided_into(&twin, "c", "doing").await;
    twin.mark_failed(&card, REASON, START_MS);
    assert_eq!(
        keys(&list(&twin).await),
        [("c".to_owned(), FailedPieceKind::Card)],
        "the twin decided into a public column is listed"
    );
}

#[tokio::test]
async fn an_entry_whose_card_is_gone_is_not_listed() {
    let rig = Rig::plain(true).await;
    let card = rig.card("k1", "todo", "t", "words").await;
    let kept = rig.card("k2", "todo", "t", "words").await;
    let orphan = rig
        .entry(WorkNodeKind::Comment, "k1-c", &card.id, "a comment")
        .await;
    let twin = rig
        .entry(WorkNodeKind::Comment, "k2-c", &kept.id, "a comment")
        .await;
    rig.mark_failed(&orphan.id, REASON, START_MS);
    rig.mark_failed(&twin.id, REASON, START_MS);
    rig::raw(&rig.path)
        .execute("DELETE FROM nodes WHERE node_id = ?1", [card.id.as_str()])
        .expect("the card's rows go");

    let page = list(&rig).await;
    let put_back = board_embed_retry(&rig.work, &rig.settings, None)
        .await
        .expect("retry");

    assert_eq!(keys(&page), [("k2".to_owned(), FailedPieceKind::Comment)]);
    assert_eq!(put_back, 1);
    assert_eq!(state(&rig, &orphan.id), failed());
}

#[tokio::test]
async fn retry_of_one_card_puts_back_its_thread_only() {
    let rig = Rig::plain(true).await;
    let card = rig.card("k1", "todo", "t", "words").await;
    let comment = rig
        .entry(WorkNodeKind::Comment, "k1-c", &card.id, "a comment")
        .await;
    let other = rig.card("k2", "todo", "t", "words").await;
    for id in [&card.id, &comment.id, &other.id] {
        rig.mark_failed(id, REASON, START_MS);
    }

    let put_back = board_embed_retry(&rig.work, &rig.settings, Some(&card.id))
        .await
        .expect("retry");

    assert_eq!(put_back, 2);
    assert_eq!(state(&rig, &card.id), waiting());
    assert_eq!(state(&rig, &comment.id), waiting());
    assert_eq!(state(&rig, &other.id), failed());
    assert_eq!(
        keys(&list(&rig).await),
        [("k2".to_owned(), FailedPieceKind::Card)]
    );
    let row = rig.queue_row(&card.id).expect("queued");
    assert_eq!((row.next_try_ms, row.last_error), (None, None));
}

#[tokio::test]
async fn retry_of_all_leaves_a_withheld_card_failed() {
    let rig = Rig::plain(true).await;
    let open = rig.card("open", "todo", "t", "words").await;
    let private = rig.card("hidden", "secret", "t", "words").await;
    let note = rig
        .entry(WorkNodeKind::Comment, "hidden-c", &private.id, "a comment")
        .await;
    for id in [&open.id, &private.id, &note.id] {
        rig.mark_failed(id, REASON, START_MS);
    }

    let page = list(&rig).await;
    let put_back = board_embed_retry(&rig.work, &rig.settings, None)
        .await
        .expect("retry");

    assert_eq!(keys(&page), [("open".to_owned(), FailedPieceKind::Card)]);
    assert_eq!(put_back, 1, "the public card only");
    assert_eq!(state(&rig, &open.id), waiting());
    assert_eq!(state(&rig, &private.id), failed());
    assert_eq!(state(&rig, &note.id), failed());
}

/// A card whose rule cannot be read is hidden as a private one is: the
/// call succeeds, and nothing tells the caller that the card exists.
#[tokio::test]
async fn a_card_whose_rule_cannot_be_read_is_neither_listed_nor_retried() {
    let rig = Rig::plain(true).await;
    let card = decided_into(&rig, "c", "doing").await;
    rig.mark_failed(&card, REASON, START_MS);
    assert_eq!(
        keys(&list(&rig).await),
        [("c".to_owned(), FailedPieceKind::Card)],
        "control: the card is listed while its decision reads"
    );
    let question = rig
        .work
        .id_for(WorkNodeKind::Question, "c-q")
        .expect("question id");
    let broken = rig::raw(&rig.path)
        .execute(
            &format!(
                "UPDATE nodes SET content = 'not json' WHERE node_id = ?1 AND {open}",
                open = open_sql("")
            ),
            [question.as_str()],
        )
        .expect("break the request");
    assert_eq!(broken, 1, "control: the request's open row");

    let all = list(&rig).await;
    let named = board_embed_failed(&rig.work, &rig.settings, Some(&card), None)
        .await
        .expect("a named card still answers");
    let put_back = board_embed_retry(&rig.work, &rig.settings, Some(&card))
        .await
        .expect("a named retry still answers");
    let put_back_all = board_embed_retry(&rig.work, &rig.settings, None)
        .await
        .expect("retry all still answers");

    assert!(all.pieces.is_empty(), "{all:?}");
    assert!(named.pieces.is_empty(), "{named:?}");
    assert_eq!((put_back, put_back_all), (0, 0));
    assert_eq!(state(&rig, &card), failed());
}
