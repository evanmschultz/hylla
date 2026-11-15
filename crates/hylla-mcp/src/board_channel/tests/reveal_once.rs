//! A card sent out of the person's own column, on both board-file formats:
//! the line that sent it carries the whole card and is the one item the
//! session is offered for it, by the serve that sent it, by a fresh serve and
//! by the pending read on any page size. Acknowledging that line, through
//! either ack tool, also receives the card, so nothing of either stays owed.
//! A session added back to the card later is told by the line that adds it.

use std::sync::Arc;

use camino::Utf8PathBuf;
use hylla_model::NodeId;
use hylla_test_support::board_format::BOARD_FORMATS;
use hylla_work::{
    BoardChange, DEVELOPER, NewCard, ReceiptStage, WorkEdgeKind, WorkGraph, WorkNodeKind,
};

use super::cursor_poll::{ME, OTHER, Stores, ids, stores};
use super::{author, card, cascade, channel, comment, names, owed_from_scratch, take};
use crate::board_channel::{ChannelEvent, SENT_AGAIN, Watcher};
use crate::tools::card::{
    BoardPendingParams, CardAckBatchParams, CardAckOutput, CardAckParams, CardToolError,
};

/// A card the person made in Drafts for `to` and then moved to Ready, so a
/// line sends it whole to them. Returns the card's id.
async fn revealed(s: &Stores, key: &str, to: &[&str]) -> NodeId {
    let declared = hylla_work::board_columns(&s.settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    let developer = author(hylla_work::DEVELOPER);
    let draft = s
        .work
        .create_card(
            NewCard {
                key: key.to_owned(),
                author: developer.clone(),
                title: format!("Draft {key}"),
                column: "drafts".to_owned(),
                body: format!("the text of {key}"),
                to: names(to),
            },
            &declared,
        )
        .await
        .expect("draft");
    place(s, &draft.id, "ready").await;
    draft.id
}

/// The person moves `card` to `column`.
async fn place(s: &Stores, card: &NodeId, column: &str) {
    let now = s.work.node(card).await.expect("card");
    hylla_work::Board::new(&s.work, &s.settings)
        .place(&now, &author(hylla_work::DEVELOPER), column, None)
        .await
        .expect("placed");
}

/// The person sets who `card` itself goes to.
async fn send_to(s: &Stores, card: &NodeId, to: &[&str]) {
    let now = s.work.node(card).await.expect("card");
    hylla_work::Board::new(&s.work, &s.settings)
        .set_recipients(&now, &author(hylla_work::DEVELOPER), names(to))
        .await
        .expect("recipients");
}

/// A served tool surface of [`ME`] on these stores, with its own connection
/// to `work.db`, as the session's serve has.
async fn tools(s: &Stores) -> crate::HyllaServer {
    let path = Utf8PathBuf::from_path_buf(s.dir.path().join("work.db")).expect("utf8");
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("a second connection");
    let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
        .await
        .expect("storage");
    crate::HyllaServer::new(crate::ScopeBinding::unrestricted(), Arc::new(storage))
        .with_notify(hylla_config::NotifyConfig::Disabled)
        .with_work(work)
        .with_settings(s.settings.clone())
        .with_board_channel(channel(None))
}

/// The ack params for `item` on the card keyed `key`.
fn on(key: &str, item: &NodeId) -> CardAckParams {
    CardAckParams {
        card_key: key.to_owned(),
        item_id: item.to_string(),
    }
}

/// [`ME`] acknowledges `items` on the card keyed `key` through the batch ack
/// tool, as a session does.
async fn ack(s: &Stores, key: &str, items: &[NodeId]) -> Vec<CardAckOutput> {
    let items = items.iter().map(|item| on(key, item)).collect();
    tools(s)
        .await
        .run_card_ack_batch(CardAckBatchParams { items })
        .await
        .expect("acknowledged")
}

/// How many Received receipts [`ME`] holds on `item`.
async fn received(s: &Stores, item: &NodeId) -> usize {
    let receipts = s
        .work
        .receipts_of(std::slice::from_ref(item))
        .await
        .expect("receipts");
    receipts[item]
        .iter()
        .filter(|r| r.to == ME && r.stage == ReceiptStage::Received)
        .count()
}

/// The next poll of `serve` hands over the line that sent the card whole,
/// carrying its text, and nothing else. Returns the line's id.
async fn the_line(serve: &mut Watcher, key: &str, step: &str) -> NodeId {
    let handed = take(serve).await;
    assert_eq!(handed.len(), 1, "{step}: {:?}", ids(&handed));
    assert_eq!(handed[0].meta["kind"], "board_change", "{step}");
    assert!(
        handed[0].content.contains(&format!("the text of {key}")),
        "{step}: the line carries the card: {}",
        handed[0].content
    );
    handed[0].item.clone()
}

/// `handed` is `card` alone, as the notice that the person added [`ME`].
fn told_added(handed: &[ChannelEvent], card: &NodeId, key: &str, step: &str) {
    assert_eq!(ids(handed), std::slice::from_ref(card), "{step}");
    assert_eq!(handed[0].meta["kind"], "card", "{step}");
    let words = format!("{DEVELOPER} added you to card {key}: Draft {key}");
    let content = &handed[0].content;
    assert!(content.contains(&words), "{step}: {content}");
}

/// `handed` is one line, on `card`, that adds [`ME`] to its recipients.
/// Returns the line's id.
async fn told_by_add_line(
    s: &Stores,
    handed: &[ChannelEvent],
    card: &NodeId,
    step: &str,
) -> NodeId {
    assert_eq!(handed.len(), 1, "{step}: {:?}", ids(handed));
    assert_eq!(handed[0].meta["kind"], "board_change", "{step}");
    assert_eq!(handed[0].meta["card_id"], "idea", "{step}");
    let line = s.work.node(&handed[0].item).await.expect("line");
    let adds_me = match &line.change {
        Some(BoardChange::Recipients { added, .. }) => added.iter().any(|a| a == ME),
        _ => false,
    };
    assert!(adds_me, "{step}: {:?}", line.change);
    assert_ne!(&line.id, card, "{step}: the line, not the card");
    line.id
}

/// The next poll of `serve` hands over nothing.
async fn quiet(serve: &mut Watcher, step: &str) {
    let handed = take(serve).await;
    assert!(handed.is_empty(), "{step}: {:?}", ids(&handed));
}

/// A full read for `serve`'s name owes nothing.
async fn none_owed(serve: &Watcher, step: &str) {
    let owed = owed_from_scratch(serve).await;
    assert!(owed.is_empty(), "{step}: a full read: {:?}", ids(&owed));
}

/// Every item id the pending read offers, page by page at `limit`, sorted.
async fn pending(tools: &crate::HyllaServer, limit: Option<u32>) -> Vec<String> {
    let mut cursor = None;
    let mut seen = Vec::new();
    loop {
        let page = tools
            .run_board_pending(BoardPendingParams { limit, cursor })
            .await
            .expect("pending");
        seen.extend(page.items.iter().map(|item| item.item_id.clone()));
        if !page.truncated {
            seen.sort();
            return seen;
        }
        cursor = page.next_cursor;
        assert!(cursor.is_some(), "a cut page gives a cursor");
    }
}

/// The pending read offers exactly `owed` on every page size, one item at a
/// time, two at a time and all at once.
async fn pending_on_every_page(s: &Stores, owed: &[&NodeId], step: &str) {
    let tools = tools(s).await;
    let mut owed: Vec<String> = owed.iter().map(|id| id.to_string()).collect();
    owed.sort();
    for limit in [None, Some(1), Some(2)] {
        let offered = pending(&tools, limit).await;
        assert_eq!(offered, owed, "{step}, limit {limit:?}");
    }
}

/// Once the session acknowledges the line that sent a card whole, it holds a
/// Received receipt on the card too, and nothing is offered: not by the serve
/// that sent the line, not by a fresh serve, not by the pending read on any
/// page size. Its owed-items head holds neither the card nor the line, so a
/// read card costs nothing on later reads. Catches a received line kept
/// owed to hold its card back, which grows every reader's head for good.
#[tokio::test]
async fn an_acknowledged_reveal_receives_its_card_and_leaves_nothing_owed() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}");
        let s = stores(format).await;
        let idea = revealed(&s, "idea", &[ME]).await;
        let mut first = s.serve();
        let line = the_line(&mut first, "idea", &step).await;
        ack(&s, "idea", std::slice::from_ref(&line)).await;
        assert_eq!(received(&s, &idea).await, 1, "{step}: the card received");
        for poll in 0..2 {
            quiet(
                &mut first,
                &format!("{step}: poll {poll} of the first serve"),
            )
            .await;
        }
        let mut fresh = s.serve();
        for poll in 0..2 {
            quiet(&mut fresh, &format!("{step}: poll {poll} of a fresh serve")).await;
        }
        none_owed(&fresh, &step).await;
        pending_on_every_page(&s, &[], &step).await;
        let at = s.work.high_water().await.expect("pin");
        let head = s
            .work
            .recipient_head_at(&names(&[ME]), at)
            .await
            .expect("head");
        for kind in [WorkNodeKind::Card, WorkNodeKind::Comment] {
            let held = head.ids_of(kind);
            assert!(held.is_empty(), "{step}: the head holds {kind:?} {held:?}");
        }
    }
}

/// A line that sent a card whole and is not yet acknowledged holds the card
/// back: the serve that sent it offers nothing more, a fresh serve offers the
/// line again, marked as sent again and still carrying the card, and the
/// pending read offers the line, not the card, on every page size. A card
/// sorts before every comment, so a page of one or two items holds the card
/// apart from its line. A card no line sent whole is offered beside it.
/// Guards against losing the card along with the duplicate.
#[tokio::test]
async fn an_unread_reveal_holds_its_card_on_every_read() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}");
        let s = stores(format).await;
        revealed(&s, "a-idea", &[ME]).await;
        let open = card(&s.work, "b-open", "developer", &[ME]).await;
        let mut first = s.serve();
        let handed = take(&mut first).await;
        assert_eq!(handed.len(), 2, "{step}: {:?}", ids(&handed));
        let line = handed
            .iter()
            .find(|event| event.meta["kind"] == "board_change")
            .expect("the line")
            .item
            .clone();
        quiet(&mut first, &format!("{step}: sent once")).await;
        let again = take(&mut s.serve()).await;
        let mut want = vec![line.clone(), open.id.clone()];
        want.sort();
        let mut got = ids(&again);
        got.sort();
        assert_eq!(got, want, "{step}: a fresh serve");
        let event = again.iter().find(|e| e.item == line).expect("the line");
        assert!(event.replay, "{step}: sent again");
        assert!(event.content.contains(SENT_AGAIN), "{step}");
        assert!(event.content.contains("the text of a-idea"), "{step}");
        pending_on_every_page(&s, &[&line, &open.id], &step).await;
    }
}

/// A session that read the line revealing a card, was then taken off the
/// card and added back, is told once, by the line that adds it back, on the
/// serve that sent the reveal, on a fresh serve (as sent again) and on the
/// pending read on every page size; the card is not offered again. Once it
/// acknowledges that line, nothing more. Catches an add-back with no notice,
/// and an add-back that sends the card a second time.
#[tokio::test]
async fn added_back_after_a_read_reveal_is_told_by_the_add_line() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}");
        let s = stores(format).await;
        let idea = revealed(&s, "idea", &[ME]).await;
        let mut first = s.serve();
        let line = the_line(&mut first, "idea", &step).await;
        ack(&s, "idea", std::slice::from_ref(&line)).await;
        quiet(&mut first, &format!("{step}: the line was read")).await;
        send_to(&s, &idea, &[OTHER]).await;
        quiet(&mut first, &format!("{step}: taken off")).await;
        send_to(&s, &idea, &[OTHER, ME]).await;
        let added = told_by_add_line(&s, &take(&mut first).await, &idea, &step).await;
        quiet(&mut first, &format!("{step}: told once")).await;
        let mut fresh = s.serve();
        let again = take(&mut fresh).await;
        let fresh_step = format!("{step}: a fresh serve");
        assert_eq!(
            told_by_add_line(&s, &again, &idea, &fresh_step).await,
            added
        );
        assert!(again[0].replay, "{step}: sent again");
        pending_on_every_page(&s, &[&added], &step).await;
        ack(&s, "idea", std::slice::from_ref(&added)).await;
        let read = format!("{step}: the add read");
        quiet(&mut first, &read).await;
        quiet(&mut s.serve(), &read).await;
        none_owed(&fresh, &read).await;
        pending_on_every_page(&s, &[], &read).await;
    }
}

/// A session that has not read the line revealing a card, and is then taken
/// off the card and added back, still gets that line, once per serve, and
/// never the card beside it; the line it was sent does not change. Once it
/// acknowledges the line, the card is received and nothing more is offered.
/// Catches a card let go alone once its unread line is read.
#[tokio::test]
async fn added_back_before_the_reveal_is_read_gets_the_line_alone() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}");
        let s = stores(format).await;
        let idea = revealed(&s, "idea", &[ME]).await;
        let mut first = s.serve();
        let line = the_line(&mut first, "idea", &step).await;
        send_to(&s, &idea, &[OTHER]).await;
        send_to(&s, &idea, &[OTHER, ME]).await;
        quiet(&mut first, &format!("{step}: the line was sent")).await;
        let again = take(&mut s.serve()).await;
        assert_eq!(ids(&again), std::slice::from_ref(&line), "{step}: fresh");
        assert!(again[0].replay, "{step}: sent again");
        assert!(again[0].content.contains("the text of idea"), "{step}");
        pending_on_every_page(&s, &[&line], &step).await;
        ack(&s, "idea", std::slice::from_ref(&line)).await;
        assert_eq!(received(&s, &idea).await, 1, "{step}: the card received");
        let read = format!("{step}: the line read");
        quiet(&mut first, &read).await;
        let mut fresh = s.serve();
        quiet(&mut fresh, &read).await;
        none_owed(&fresh, &read).await;
        pending_on_every_page(&s, &[], &read).await;
    }
}

/// A session that read the line revealing a card, and then saw someone else
/// added to it, is told of that add by its line and never offered the card.
/// Guards the card's receipt against letting an add of another reader send
/// the card.
#[tokio::test]
async fn another_added_after_a_read_reveal_sends_only_that_line() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}");
        let s = stores(format).await;
        let idea = revealed(&s, "idea", &[ME]).await;
        let mut first = s.serve();
        let line = the_line(&mut first, "idea", &step).await;
        ack(&s, "idea", std::slice::from_ref(&line)).await;
        send_to(&s, &idea, &[ME, OTHER]).await;
        let told = take(&mut first).await;
        assert_eq!(told.len(), 1, "{step}: {:?}", ids(&told));
        assert_eq!(told[0].meta["kind"], "board_change", "{step}");
        assert!(!told[0].content.contains("the text of idea"), "{step}");
        let added = told[0].item.clone();
        let again = take(&mut s.serve()).await;
        assert_eq!(ids(&again), std::slice::from_ref(&added), "{step}: fresh");
        pending_on_every_page(&s, &[&added], &step).await;
        ack(&s, "idea", std::slice::from_ref(&added)).await;
        let read = format!("{step}: all read");
        quiet(&mut first, &read).await;
        quiet(&mut s.serve(), &read).await;
        pending_on_every_page(&s, &[], &read).await;
    }
}

/// `hylla_card_ack` and `hylla_card_ack_batch` each receive the card with the
/// line that sent it whole, and each answers one row per item named: a line
/// acknowledged twice, a batch naming the line twice, and a batch naming the
/// line and the card each leave one receipt on the line and one on the card.
/// Catches a tool that writes only the line's receipt, and a card receipt
/// written twice or reported as an extra row.
#[tokio::test]
async fn either_ack_tool_receives_the_card_with_its_line_once() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}");
        let s = stores(format).await;
        let tools = tools(&s).await;

        let one = revealed(&s, "one", &[ME]).await;
        let line = the_line(&mut s.serve(), "one", &step).await;
        for first_time in [true, false] {
            let out = tools.run_card_ack(on("one", &line)).await.expect("ack");
            assert_eq!(out.item_id, line.to_string(), "{step}");
            assert_eq!(out.written, first_time, "{step}: written once");
        }
        assert_eq!(received(&s, &line).await, 1, "{step}: one, the line");
        assert_eq!(received(&s, &one).await, 1, "{step}: one, the card");

        let two = revealed(&s, "two", &[ME]).await;
        let line = the_line(&mut s.serve(), "two", &step).await;
        let out = ack(&s, "two", &[line.clone(), line.clone()]).await;
        assert_eq!(out.len(), 1, "{step}: two: {out:?}");
        assert_eq!(out[0].item_id, line.to_string(), "{step}");
        assert_eq!(received(&s, &line).await, 1, "{step}: two, the line");
        assert_eq!(received(&s, &two).await, 1, "{step}: two, the card");

        let three = revealed(&s, "three", &[ME]).await;
        let line = the_line(&mut s.serve(), "three", &step).await;
        let out = ack(&s, "three", &[line.clone(), three.clone()]).await;
        let rows: Vec<&str> = out.iter().map(|row| row.item_id.as_str()).collect();
        assert_eq!(rows, [line.to_string(), three.to_string()], "{step}");
        assert!(out.iter().all(|row| row.written), "{step}: {out:?}");
        assert_eq!(received(&s, &line).await, 1, "{step}: three, the line");
        assert_eq!(received(&s, &three).await, 1, "{step}: three, the card");

        let mut fresh = s.serve();
        quiet(&mut fresh, &format!("{step}: all read")).await;
        none_owed(&fresh, &step).await;
        pending_on_every_page(&s, &[], &step).await;
    }
}

/// The line that revealed `card`, read from the whole board.
async fn reveal_line(s: &Stores, card: &NodeId) -> NodeId {
    let head = s.work.head().await.expect("board");
    head.sources_into(card, WorkEdgeKind::On)
        .into_iter()
        .find(|id| {
            let line = head.node_ref(id).expect("line");
            matches!(line.change, Some(BoardChange::Moved { revealed: true, .. }))
        })
        .expect("the reveal line")
}

/// A session acknowledging a reveal line sent to someone else is refused, and
/// holds no receipt on the line or the card. Guards the card's receipt against
/// going to a reader the line never reached.
#[tokio::test]
async fn a_reveal_to_another_reader_gives_no_card_receipt() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}");
        let s = stores(format).await;
        let idea = revealed(&s, "idea", &[OTHER]).await;
        let line = reveal_line(&s, &idea).await;
        let refused = tools(&s).await.run_card_ack(on("idea", &line)).await;
        assert!(
            matches!(refused, Err(CardToolError::NotAddressed { .. })),
            "{step}: {refused:?}"
        );
        assert_eq!(received(&s, &line).await, 0, "{step}: the line");
        assert_eq!(received(&s, &idea).await, 0, "{step}: the card");
    }
}

/// A card made in an open column for the session goes once, is offered again
/// by a fresh serve until acknowledged, and once acknowledged is offered by no
/// serve. Guards the reveal rule against holding back a card no line sent
/// whole.
#[tokio::test]
async fn an_open_card_goes_until_acknowledged_and_then_never() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}");
        let s = stores(format).await;
        let on = card(&s.work, "open", "developer", &[ME]).await;
        let mut first = s.serve();
        assert_eq!(
            ids(&take(&mut first).await),
            std::slice::from_ref(&on.id),
            "{step}"
        );
        let again = take(&mut s.serve()).await;
        assert_eq!(ids(&again), std::slice::from_ref(&on.id), "{step}");
        assert!(again[0].replay, "{step}: sent again");
        ack(&s, "open", std::slice::from_ref(&on.id)).await;
        quiet(&mut first, &format!("{step}: the first serve")).await;
        quiet(&mut s.serve(), &format!("{step}: a fresh serve")).await;
    }
}

/// A session that read the line revealing a card and was then taken off it
/// hears nothing: not then, and not when the card's thread goes on without
/// it. Guards the add-back notice against reading a removal as an add.
#[tokio::test]
async fn taken_off_after_a_read_reveal_hears_nothing() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}");
        let s = stores(format).await;
        let idea = revealed(&s, "idea", &[ME]).await;
        let mut first = s.serve();
        let line = the_line(&mut first, "idea", &step).await;
        ack(&s, "idea", std::slice::from_ref(&line)).await;
        send_to(&s, &idea, &[OTHER]).await;
        quiet(&mut first, &format!("{step}: taken off")).await;
        let now = s.work.node(&idea).await.expect("card");
        comment(&s.work, &now, "later", "developer", &[OTHER]).await;
        quiet(&mut first, &format!("{step}: later")).await;
        let mut fresh = s.serve();
        quiet(&mut fresh, &format!("{step}: a fresh serve")).await;
        none_owed(&fresh, &step).await;
        pending_on_every_page(&s, &[], &step).await;
    }
}

/// A card revealed while the session was not among its recipients, and the
/// session added afterwards, goes to the session once, by the card naming who
/// added it, on every serve and on the pending read on every page size.
/// Catches a rule that treats a line adding the session as one sending the
/// card whole, which leaves the session no notice at all.
#[tokio::test]
async fn added_after_a_reveal_to_others_is_told_once_by_the_card() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}");
        let s = stores(format).await;
        let idea = revealed(&s, "idea", &[OTHER]).await;
        let mut first = s.serve();
        quiet(&mut first, &format!("{step}: not to the session")).await;
        send_to(&s, &idea, &[OTHER, ME]).await;
        told_added(&take(&mut first).await, &idea, "idea", &step);
        quiet(&mut first, &format!("{step}: told once")).await;
        let again = take(&mut s.serve()).await;
        told_added(&again, &idea, "idea", &format!("{step}: a fresh serve"));
        pending_on_every_page(&s, &[&idea], &step).await;
        ack(&s, "idea", std::slice::from_ref(&idea)).await;
        let read = format!("{step}: the card read");
        quiet(&mut first, &read).await;
        quiet(&mut s.serve(), &read).await;
        pending_on_every_page(&s, &[], &read).await;
    }
}

/// A card revealed, its line read, then put back in the person's column and
/// revealed again: the second line goes whole once and the card never goes on
/// its own, on the serve, on a fresh serve and on the pending read on every
/// page size. Guards the card's receipt from the first line against hiding
/// the second.
#[tokio::test]
async fn a_second_reveal_goes_whole_once_and_the_card_never_alone() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}");
        let s = stores(format).await;
        let idea = revealed(&s, "idea", &[ME]).await;
        let mut first = s.serve();
        let line = the_line(&mut first, "idea", &step).await;
        ack(&s, "idea", std::slice::from_ref(&line)).await;
        place(&s, &idea, "drafts").await;
        place(&s, &idea, "ready").await;
        let told = take(&mut first).await;
        assert!(!ids(&told).contains(&idea), "{step}: {:?}", ids(&told));
        let whole: Vec<&ChannelEvent> = told
            .iter()
            .filter(|event| event.content.contains("the text of idea"))
            .collect();
        assert_eq!(whole.len(), 1, "{step}: {:?}", ids(&told));
        let second = whole[0].item.clone();
        assert_ne!(second, line, "{step}: the second line");
        quiet(&mut first, &format!("{step}: once")).await;
        let again = take(&mut s.serve()).await;
        assert_eq!(ids(&again), ids(&told), "{step}: a fresh serve");
        let told = ids(&told);
        pending_on_every_page(&s, &told.iter().collect::<Vec<_>>(), &step).await;
        ack(&s, "idea", &told).await;
        let read = format!("{step}: all read");
        quiet(&mut first, &read).await;
        quiet(&mut s.serve(), &read).await;
        pending_on_every_page(&s, &[], &read).await;
    }
}
