//! More than one item of a slice gone, and a receipt write refused for a
//! reason that is not a gone item, on both board-file formats. Gone items
//! leave the batch and the rest are recorded; any other refusal ends the
//! slice with its own failure and records nothing.

use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;

use futures::future::BoxFuture;
use hylla_model::NodeId;
use hylla_storage::StorageError;
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat};
use hylla_work::{WorkError, WorkGraph};

use super::super::cursor_poll::{ME, OTHER, ids, stores};
use super::super::{card, comment};
use super::{Owed, delete, delivered, hooked, patient, serves_on, taking, taking_then};
use crate::board_channel::BoardChannelError;
use crate::board_channel::send_slice::Slice;

/// Deletes each card `cards` names, in turn, through `work`.
fn delete_each(work: Arc<WorkGraph>, cards: Vec<NodeId>) -> BoxFuture<'static, ()> {
    Box::pin(async move {
        for id in cards {
            delete(Arc::clone(&work), id).await;
        }
    })
}

/// The serve sends three items on three cards; after the last send and before
/// the slice records them, another handle deletes all three cards. The slice
/// ends without a failure and records nothing, and the next poll hands over a
/// new item on a new card, and none of the three again.
/// Catches a slice that fails once every item it sent has left the batch, or
/// that holds a gone item as sent.
#[tokio::test]
async fn every_item_of_a_slice_gone_leaves_the_serve_running() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}: every card deleted after the send");
        let s = stores(format).await;
        let owed = Owed::new(&s.work).await;
        let rival = super::super::work(&s.dir).await;
        let mut watcher = patient(&s);
        let mut pending = watcher.poll().await.expect("poll");
        let all = owed.cards.iter().map(|c| c.id.clone()).collect();
        let gone = delete_each(rival, all);
        let ended = watcher.send_slice(&mut pending, taking_then(3, gone)).await;
        assert!(matches!(ended, Ok(Slice::Sent)), "{step}: {ended:?}");
        assert!(pending.is_empty(), "{step}");
        for item in &owed.said {
            assert!(
                !delivered(&s.work, item).await,
                "{step}: {item:?} holds none"
            );
            assert!(!watcher.sent.contains(item), "{step}: {item:?} not held");
        }
        let on = card(&s.work, "d", "developer", &[]).await;
        let later = comment(&s.work, &on, "later", OTHER, &[ME]).await;
        let mut next = watcher.poll().await.expect("the next poll runs");
        let handed = ids(&next);
        assert!(handed.contains(&later.id), "{step}: {handed:?}");
        for item in &owed.said {
            assert!(!handed.contains(item), "{step}: {item:?} again: {handed:?}");
        }
        let ended = watcher.send_slice(&mut next, taking()).await;
        assert!(matches!(ended, Ok(Slice::Sent)), "{step}: {ended:?}");
        assert!(delivered(&s.work, &later.id).await, "{step}: the new item");
    }
}

/// Two of the three cards are deleted after the last send, before the slice
/// records: both items leave the batch, the third is recorded, the serve goes
/// on. Catches a slice that drops only the first gone item and then fails on
/// the second.
#[tokio::test]
async fn two_cards_deleted_after_their_items_went_leave_the_third_recorded() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}: two deleted after the send");
        let s = stores(format).await;
        let owed = Owed::new(&s.work).await;
        let rival = super::super::work(&s.dir).await;
        let mut watcher = patient(&s);
        let mut pending = watcher.poll().await.expect("poll");
        let two = vec![owed.cards[1].id.clone(), owed.cards[2].id.clone()];
        let gone = delete_each(rival, two);
        let ended = watcher.send_slice(&mut pending, taking_then(3, gone)).await;
        assert!(matches!(ended, Ok(Slice::Sent)), "{step}: {ended:?}");
        for item in &owed.said[1..] {
            assert!(
                !delivered(&s.work, item).await,
                "{step}: {item:?} holds none"
            );
        }
        let kept = [owed.said[0].clone()];
        serves_on(&s, &mut watcher, &owed, &kept, None, false, &step).await;
    }
}

/// The same two cards are deleted inside the receipt write: on Legacy after
/// the write read the items and before its pin, so the write is refused for
/// one gone item and its retry finds the other gone; on Compact just before
/// the table stamp, which reads no item, so the gone items may hold rows.
/// Catches a retry that is refused again by the second gone item.
#[tokio::test]
async fn two_cards_deleted_inside_the_receipt_write_leave_the_third_recorded() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}: two deleted inside the write");
        let s = stores(format).await;
        let owed = Owed::new(&s.work).await;
        let mut watcher = patient(&s);
        let mut pending = watcher.poll().await.expect("poll");
        let (faulty, graph) = hooked(&s).await;
        let two = vec![owed.cards[1].id.clone(), owed.cards[2].id.clone()];
        let gone = delete_each(Arc::clone(&s.work), two);
        let hook = match format {
            BoardFormat::Legacy => &faulty.at_high_water,
            BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
            BoardFormat::Compact => &faulty.before_receipt_stamp,
        };
        *hook.lock().expect("hook") = Some(gone);
        let real = std::mem::replace(&mut watcher.work, Arc::new(graph));
        let ended = watcher.send_slice(&mut pending, taking()).await;
        watcher.work = real;
        assert!(
            hook.lock().expect("hook").is_none(),
            "{step}: the deletes landed inside the write"
        );
        assert!(matches!(ended, Ok(Slice::Sent)), "{step}: {ended:?}");
        if format == BoardFormat::Legacy {
            for item in &owed.said[1..] {
                assert!(
                    !delivered(&s.work, item).await,
                    "{step}: {item:?} holds none"
                );
            }
        }
        let kept = [owed.said[0].clone()];
        serves_on(&s, &mut watcher, &owed, &kept, None, false, &step).await;
    }
}

/// A receipt write the store refuses, with every item still on the board,
/// ends the slice with that refusal: nothing is recorded or held as sent.
/// An id that never held a row stays loud too; `send_faults` holds that one.
/// Catches a slice that drops items for any refused write, not only for a
/// gone item.
#[tokio::test]
async fn a_refused_receipt_write_ends_the_slice_with_its_failure() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}: the receipt write refused");
        let s = stores(format).await;
        let owed = Owed::new(&s.work).await;
        let mut watcher = patient(&s);
        let mut pending = watcher.poll().await.expect("poll");
        let (faulty, graph) = hooked(&s).await;
        faulty.refuse_receipt_writes.store(true, SeqCst);
        let real = std::mem::replace(&mut watcher.work, Arc::new(graph));
        let ended = watcher.send_slice(&mut pending, taking()).await;
        watcher.work = real;
        assert!(
            matches!(
                ended,
                Err(BoardChannelError::Work(WorkError::Storage(
                    StorageError::ReadOnlyView { .. }
                )))
            ),
            "{step}: {ended:?}"
        );
        for item in &owed.said {
            assert!(
                !delivered(&s.work, item).await,
                "{step}: {item:?} holds none"
            );
            assert!(!watcher.sent.contains(item), "{step}: {item:?} not held");
        }
    }
}
