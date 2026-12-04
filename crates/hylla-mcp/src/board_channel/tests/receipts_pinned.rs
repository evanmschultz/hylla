//! Receipts recorded after a read's pin, through a second connection, on
//! both board-file formats: the pending pages and the served poll hand over
//! every item the reader has not received, each once. A Legacy file reads
//! receipts at the pin; a Compact file reads its receipt table whole, so a
//! Received stage by the reader, recorded after the pin, can take that one
//! item out of a read pinned before it. Nothing else leaves.

use std::collections::BTreeMap;
use std::sync::Arc;

use camino::Utf8PathBuf;
use hylla_model::NodeId;
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat};
use hylla_work::{ReceiptStage, WorkGraph};

use super::cursor_poll::{ME, OTHER, Stores, applied, ids, polled, stores};
use super::{author, card, cascade, channel, comment, take};
use crate::testing::Faulty;
use crate::tools::card::BoardPendingParams;

/// A card to the reader and four comments on it to the reader; `z` is to
/// another reader too. `x` gets the reader's Received, `y` the reader's
/// Delivered, `z` the other reader's Received, `w` nothing.
struct Items {
    card: NodeId,
    x: NodeId,
    y: NodeId,
    z: NodeId,
    w: NodeId,
}

impl Items {
    async fn new(work: &WorkGraph) -> Self {
        let on = card(work, "c", "developer", &[ME]).await;
        let x = comment(work, &on, "x", OTHER, &[ME]).await.id;
        let y = comment(work, &on, "y", OTHER, &[ME]).await.id;
        let z = comment(work, &on, "z", OTHER, &[ME, OTHER]).await.id;
        let w = comment(work, &on, "w", OTHER, &[ME]).await.id;
        Self {
            card: on.id,
            x,
            y,
            z,
            w,
        }
    }

    fn all(&self) -> Vec<NodeId> {
        let mut all = vec![
            self.card.clone(),
            self.x.clone(),
            self.y.clone(),
            self.z.clone(),
            self.w.clone(),
        ];
        all.sort();
        all
    }
}

/// The three stamps, through `work`.
async fn stamp(work: &WorkGraph, x: &NodeId, y: &NodeId, z: &NodeId) {
    for (item, by, stage) in [
        (x, ME, ReceiptStage::Received),
        (y, ME, ReceiptStage::Delivered),
        (z, OTHER, ReceiptStage::Received),
    ] {
        work.record_receipt(item, &author(by), stage)
            .await
            .expect("stamp");
    }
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

/// Pages of `hylla_board_pending` of size 1, 2 and unbounded. The stamps land
/// through the test's own connection as the hooked page's pin is read, after
/// that pin and before its candidates and their receipts are read: on the
/// second page when pages are bounded, on the only one when not. Every item
/// but `x` goes exactly once across the pages. `x` goes at most once: on
/// Legacy exactly when a page read at a pin before the stamps reaches it (the
/// first two pages); on Compact only when the first page, read before the
/// stamps were written, reaches it. Catches a page that drops an item the
/// reader has not received, and one that hands an item over twice.
#[tokio::test]
async fn pending_pages_hand_over_each_unreceived_item_once() {
    for format in BOARD_FORMATS {
        for limit in [Some(1_u32), Some(2), None] {
            pages_once(format, limit).await;
        }
    }
}

async fn pages_once(format: BoardFormat, limit: Option<u32>) {
    let step = format!("{format:?}, pages of {limit:?}");
    let s = stores(format).await;
    let items = Items::new(&s.work).await;
    let (faulty, reader) = hooked(&s).await;
    let corpus = hylla_storage_sqlite::SqliteStorage::open_in_memory()
        .await
        .expect("corpus");
    let server = crate::HyllaServer::new(crate::ScopeBinding::unrestricted(), Arc::new(corpus))
        .with_notify(hylla_config::NotifyConfig::Disabled)
        .with_settings(s.settings.clone())
        .with_work(reader)
        .with_board_channel(channel(None));
    let rival = Arc::clone(&s.work);
    let (x, y, z) = (items.x.clone(), items.y.clone(), items.z.clone());
    let mut hook: Option<futures::future::BoxFuture<'static, ()>> = Some(Box::pin(async move {
        stamp(&rival, &x, &y, &z).await;
    }));
    let hooked_page = usize::from(limit.is_some());
    let mut pages: Vec<Vec<String>> = Vec::new();
    let mut cursor = None;
    loop {
        if pages.len() == hooked_page {
            *faulty.after_high_water.lock().expect("hook") = hook.take();
        }
        let page = server
            .run_board_pending(BoardPendingParams {
                limit,
                cursor: cursor.take(),
            })
            .await
            .expect("page");
        pages.push(page.items.iter().map(|item| item.item_id.clone()).collect());
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
        assert!(pages.len() <= 10, "{step}: the pages end");
    }
    assert!(
        faulty.after_high_water.lock().expect("hook").is_none(),
        "{step}: the stamps landed"
    );
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for id in pages.iter().flatten() {
        *seen.entry(id.clone()).or_default() += 1;
    }
    let all: Vec<String> = items.all().iter().map(ToString::to_string).collect();
    for id in &all {
        let times = seen.get(id).copied().unwrap_or(0);
        if *id == items.x.to_string() {
            assert!(times <= 1, "{step}: x went {times} times: {pages:?}");
        } else {
            assert_eq!(times, 1, "{step}: {id} went {times} times: {pages:?}");
        }
    }
    assert!(seen.keys().all(|id| all.contains(id)), "{step}: {pages:?}");
    let rank = all
        .iter()
        .position(|id| *id == items.x.to_string())
        .expect("x");
    // The ranks the pages read at a pin before the stamps reach, and that
    // read receipts at that pin.
    let honoured = match (format, limit) {
        (BoardFormat::Legacy, Some(limit)) => (hooked_page + 1) * limit as usize,
        (BoardFormat::Legacy, None) => usize::MAX,
        (BoardFormat::Compact, Some(limit)) => hooked_page * limit as usize,
        (BoardFormat::Compact, None) => 0,
        (BoardFormat::Lean, _) => unreachable!("no board suite runs over Lean"),
    };
    let x_went = seen.contains_key(&items.x.to_string());
    assert_eq!(
        x_went,
        rank < honoured,
        "{step}: x at rank {rank}: {pages:?}"
    );
}

/// The served poll. Its first poll hands over all five and, before the serve
/// records its own Delivered, the stamps land through another connection,
/// `y`'s Delivered among them. The next poll reads the receipt changes, as
/// the reader's own Received on `x` reaches what it holds, and hands nothing
/// over again: not `y`, whose Delivered row changed, nor anything else; `x`
/// leaves the head, and `y` and `z` stay owed. A poll after it hands over
/// nothing either. The stamps land between two polls, not inside one.
/// Catches a serve that
/// re-sends an item because its Delivered stage was written elsewhere.
#[tokio::test]
async fn a_delivery_stamped_elsewhere_is_not_handed_over_again() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let rival = super::work(&s.dir).await;
        let items = Items::new(&s.work).await;
        let mut watcher = s.serve();
        let first = watcher.poll().await.expect("poll");
        let mut handed = ids(&first);
        handed.sort();
        assert_eq!(handed, items.all(), "{format:?}: all five go");
        stamp(&rival, &items.x, &items.y, &items.z).await;
        watcher.delivered_batch(&first).await.expect("delivered");
        let step = format!("{format:?}: after the stamps");
        let next = polled(&mut watcher).await;
        assert!(applied(next.read), "{step}: {:?}", next.read);
        assert!(next.events.is_empty(), "{step}: {:?}", ids(&next.events));
        let head = watcher.read.view().expect("a held head");
        assert!(!head.is_delivery_candidate(&items.x), "{step}: x received");
        for id in [&items.card, &items.y, &items.z, &items.w] {
            assert!(head.is_delivery_candidate(id), "{step}: {id:?} still owed");
        }
        assert!(
            take(&mut watcher).await.is_empty(),
            "{format:?}: nothing goes twice"
        );
    }
}
