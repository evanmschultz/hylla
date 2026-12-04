//! A card deleted or archived while the serve sends a slice that holds an
//! item on it, on both board-file formats. The serve goes on: the items that
//! still exist get their Delivered receipts, the gone item gets none, the
//! serve does not send what went again, and its next poll still hands over a
//! new item. Only Received stops a later serve offering an item; within one
//! serve, what it recorded as sent is not sent again.

use std::sync::Arc;
use std::time::Duration;

use camino::Utf8PathBuf;
use futures::future::BoxFuture;
use hylla_model::NodeId;
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat};
use hylla_work::{ReceiptStage, WorkGraph, WorkNode};
use rmcp::service::ServiceError;

use super::cursor_poll::{ME, OTHER, Stores, ids, stores};
use super::{author, card, cascade, comment};
use crate::board_channel::send_slice::Slice;
use crate::board_channel::{BoardChannel, ChannelEvent, Watcher};
use crate::testing::Faulty;

mod batch;
mod folded;
mod refusals;
mod served;

/// A serve of [`ME`] whose poll interval never cuts a slice short.
fn patient(s: &Stores) -> Watcher {
    Watcher::start(
        BoardChannel::new(Duration::from_secs(3_600), author(ME), None),
        Arc::clone(&s.work),
        Some(s.settings.clone()),
    )
}

/// A transport stand-in that takes every send and runs `call` once, after
/// the `after`th send went and before the slice records anything.
fn taking_then(
    after: usize,
    call: BoxFuture<'static, ()>,
) -> impl FnMut(&ChannelEvent) -> BoxFuture<'static, Result<(), ServiceError>> {
    let mut sends = 0;
    let mut call = Some(call);
    move |_: &ChannelEvent| -> BoxFuture<'static, Result<(), ServiceError>> {
        sends += 1;
        let now = if sends == after { call.take() } else { None };
        Box::pin(async move {
            if let Some(call) = now {
                call.await;
            }
            Ok(())
        })
    }
}

/// A transport stand-in that takes every send.
fn taking() -> impl FnMut(&ChannelEvent) -> BoxFuture<'static, Result<(), ServiceError>> {
    |_: &ChannelEvent| -> BoxFuture<'static, Result<(), ServiceError>> {
        Box::pin(async { Ok(()) })
    }
}

/// Three cards, each with one comment to [`ME`]: `said[n]` is on `cards[n]`.
struct Owed {
    cards: Vec<WorkNode>,
    said: Vec<NodeId>,
}

impl Owed {
    async fn new(work: &WorkGraph) -> Self {
        let mut cards = Vec::new();
        let mut said = Vec::new();
        for key in ["a", "b", "c"] {
            let on = card(work, key, "developer", &[]).await;
            said.push(
                comment(work, &on, &format!("to-me-{key}"), OTHER, &[ME])
                    .await
                    .id,
            );
            cards.push(on);
        }
        Self { cards, said }
    }

    fn all(&self) -> Vec<NodeId> {
        sorted(self.said.clone())
    }
}

fn sorted(mut items: Vec<NodeId>) -> Vec<NodeId> {
    items.sort();
    items
}

/// Whether `item` holds a Delivered receipt from [`ME`]. An item with no
/// entry in the answer holds none.
async fn delivered(work: &WorkGraph, item: &NodeId) -> bool {
    let receipts = work
        .receipts_of(std::slice::from_ref(item))
        .await
        .expect("receipts");
    receipts.get(item).is_some_and(|list| {
        list.iter()
            .any(|r| r.to == ME && r.stage == ReceiptStage::Delivered)
    })
}

/// A graph over a second handle on the board file, with [`Faulty`]'s hooks.
async fn hooked(s: &Stores) -> (Arc<Faulty>, WorkGraph) {
    let path = Utf8PathBuf::from_path_buf(s.dir.path().join("work.db")).expect("utf8");
    let inner = hylla_work::open_sqlite_at(&path, &cascade())
        .await
        .expect("second handle");
    let faulty = Arc::new(Faulty::over(Arc::new(inner)));
    let work = WorkGraph::from_storage(Arc::clone(&faulty) as Arc<dyn hylla_storage::Storage>)
        .await
        .expect("hooked graph");
    (faulty, work)
}

/// Deletes the card `id` names, as it reads now, through `work`.
fn delete(work: Arc<WorkGraph>, id: NodeId) -> BoxFuture<'static, ()> {
    Box::pin(async move {
        let card = work.node(&id).await.expect("the card reads");
        work.delete_card(&card).await.expect("the card is deleted");
    })
}

/// Archives the card `id` names, as it reads now, through `work`.
fn archive(work: Arc<WorkGraph>, id: NodeId) -> BoxFuture<'static, ()> {
    Box::pin(async move {
        let card = work.node(&id).await.expect("the card reads");
        work.archive_card(&card, author("developer"))
            .await
            .expect("the card is archived");
    })
}

/// Holds the serve to what a correct one does once its slice of `owed` was
/// recorded: every item in `kept` holds a Delivered receipt and is held as
/// sent, `gone` holds none unless `gone_may_hold` (a Compact table row stamped
/// after the delete), and the next poll runs and hands over a new item to
/// [`ME`] and none of the three again; that item then goes and is recorded.
async fn serves_on(
    s: &Stores,
    watcher: &mut Watcher,
    owed: &Owed,
    kept: &[NodeId],
    gone: Option<&NodeId>,
    gone_may_hold: bool,
    step: &str,
) {
    for item in kept {
        assert!(delivered(&s.work, item).await, "{step}: {item:?} delivered");
        assert!(watcher.sent.contains(item), "{step}: {item:?} held as sent");
    }
    if let Some(gone) = gone
        && !gone_may_hold
    {
        assert!(
            !delivered(&s.work, gone).await,
            "{step}: the gone item holds no receipt"
        );
    }
    let later = comment(&s.work, &owed.cards[0], "later", OTHER, &[ME]).await;
    let mut next = watcher.poll().await.expect("the next poll runs");
    let handed = ids(&next);
    assert!(
        handed.contains(&later.id),
        "{step}: the new item goes: {handed:?}"
    );
    for item in &owed.said {
        assert!(!handed.contains(item), "{step}: {item:?} again: {handed:?}");
    }
    let ended = watcher.send_slice(&mut next, taking()).await;
    assert!(matches!(ended, Ok(Slice::Sent)), "{step}: {ended:?}");
    assert!(
        delivered(&s.work, &later.id).await,
        "{step}: the new item recorded"
    );
}

/// The serve sends three items on three cards; after the last send and
/// before the slice records them, another handle deletes the middle card with
/// its thread. The delete lands before the receipt write reads the items, so
/// this is the route where the write finds the item gone. The slice ends
/// without a failure, the two items left are recorded and the serve goes on.
/// Catches a serve whose one receipt write for the slice is refused whole by
/// one gone item, so the serve ends and the session gets no more board items.
#[tokio::test]
async fn a_card_deleted_after_its_item_went_leaves_the_serve_running() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}: deleted after the send");
        let s = stores(format).await;
        let owed = Owed::new(&s.work).await;
        let rival = super::work(&s.dir).await;
        let mut watcher = patient(&s);
        let mut pending = watcher.poll().await.expect("poll");
        assert_eq!(sorted(ids(&pending)), owed.all(), "{step}");
        let mid = delete(rival, owed.cards[1].id.clone());
        let ended = watcher.send_slice(&mut pending, taking_then(3, mid)).await;
        assert!(matches!(ended, Ok(Slice::Sent)), "{step}: {ended:?}");
        assert!(pending.is_empty(), "{step}");
        let kept = [owed.said[0].clone(), owed.said[2].clone()];
        serves_on(
            &s,
            &mut watcher,
            &owed,
            &kept,
            Some(&owed.said[1]),
            false,
            &step,
        )
        .await;
    }
}

/// The same, with the delete landing after the receipt write read the items
/// and before the write reaches the store: on Legacy as the write reads the
/// board's mark, before its pin; on Compact just before the receipt table
/// stamp. The slice ends without a failure and the serve goes on. A Compact
/// stamp does not read the item, so the gone item may hold a row there, as
/// rows stamped before a delete do; that row is not this test's concern.
/// Catches a Legacy write refused whole because its receipt edge points at a
/// node closed since the read.
#[tokio::test]
async fn a_card_deleted_inside_the_receipt_write_leaves_the_serve_running() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}: deleted inside the write");
        let s = stores(format).await;
        let owed = Owed::new(&s.work).await;
        let mut watcher = patient(&s);
        let mut pending = watcher.poll().await.expect("poll");
        assert_eq!(sorted(ids(&pending)), owed.all(), "{step}");
        let (faulty, graph) = hooked(&s).await;
        let mid = delete(Arc::clone(&s.work), owed.cards[1].id.clone());
        let hook = match format {
            BoardFormat::Legacy => &faulty.at_high_water,
            BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
            BoardFormat::Compact => &faulty.before_receipt_stamp,
        };
        *hook.lock().expect("hook") = Some(mid);
        let real = std::mem::replace(&mut watcher.work, Arc::new(graph));
        let ended = watcher.send_slice(&mut pending, taking()).await;
        watcher.work = real;
        assert!(
            hook.lock().expect("hook").is_none(),
            "{step}: the delete landed inside the write"
        );
        assert!(
            s.work.node(&owed.cards[1].id).await.is_err(),
            "{step}: the card is gone"
        );
        assert!(matches!(ended, Ok(Slice::Sent)), "{step}: {ended:?}");
        let kept = [owed.said[0].clone(), owed.said[2].clone()];
        let gone_may_hold = format == BoardFormat::Compact;
        serves_on(
            &s,
            &mut watcher,
            &owed,
            &kept,
            Some(&owed.said[1]),
            gone_may_hold,
            &step,
        )
        .await;
    }
}

/// The control: the middle card is archived, not deleted, at the same point.
/// Archive writes a new version of the card and leaves its thread as it was,
/// so every item still reads and all three are recorded as delivered.
/// Catches a slice that drops a receipt for an item that is only hidden.
#[tokio::test]
async fn a_card_archived_after_its_item_went_has_every_item_recorded() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}: archived after the send");
        let s = stores(format).await;
        let owed = Owed::new(&s.work).await;
        let rival = super::work(&s.dir).await;
        let mut watcher = patient(&s);
        let mut pending = watcher.poll().await.expect("poll");
        assert_eq!(sorted(ids(&pending)), owed.all(), "{step}");
        let mid = archive(rival, owed.cards[1].id.clone());
        let ended = watcher.send_slice(&mut pending, taking_then(3, mid)).await;
        assert!(matches!(ended, Ok(Slice::Sent)), "{step}: {ended:?}");
        assert!(
            s.work
                .node(&owed.cards[1].id)
                .await
                .expect("the card reads")
                .archived,
            "{step}: archived"
        );
        serves_on(&s, &mut watcher, &owed, &owed.said, None, false, &step).await;
    }
}
