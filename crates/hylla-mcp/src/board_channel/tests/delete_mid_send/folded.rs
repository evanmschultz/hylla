//! A send queue built from a folded advance of the cursor, as most polls of
//! a long serve are, on both board-file formats: a card deleted after the
//! send, inside the receipt write, or before the poll that folds its item in.
//! The serve goes on as it does when its queue came from a full read.

use std::sync::Arc;

use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat};

use super::super::card;
use super::super::cursor_poll::{Stores, applied, ids, stores};
use super::{Owed, delete, delivered, hooked, patient, serves_on, sorted, taking, taking_then};
use crate::board_channel::send_slice::Slice;
use crate::board_channel::{ChannelEvent, Watcher};

/// A serve whose first poll read the board whole and found nothing owed,
/// and three items on three cards written for the serve since.
async fn read_once_then_owed(s: &Stores, step: &str) -> (Watcher, Owed) {
    card(&s.work, "seed", "developer", &[]).await;
    let mut watcher = patient(s);
    let first = watcher.poll().await.expect("the first poll");
    assert!(
        first.is_empty(),
        "{step}: nothing owed yet: {:?}",
        ids(&first)
    );
    assert!(
        watcher.last.is_some(),
        "{step}: the first poll read the board"
    );
    let owed = Owed::new(&s.work).await;
    (watcher, owed)
}

/// The poll after the first: its queue comes from a folded advance, and the
/// serve's read mark moves to it.
async fn folded_poll(watcher: &mut Watcher, step: &str) -> Vec<ChannelEvent> {
    let before = watcher.last;
    let pending = watcher.poll().await.expect("the folded poll");
    let read = watcher.read.advances.last().copied();
    assert!(
        applied(read),
        "{step}: the queue comes from a fold: {read:?}"
    );
    assert_ne!(watcher.last, before, "{step}: the read mark moved");
    pending
}

/// The serve folds three new items into its queue and sends them; after the
/// last send and before the slice records them, another handle deletes the
/// middle card. The slice ends without a failure, the two items left are
/// recorded and the serve goes on. Catches a check for a gone item that holds
/// only against the full read's mark, so a queue from a fold fails whole.
#[tokio::test]
async fn a_card_deleted_after_a_folded_queue_went_leaves_the_serve_running() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}: folded, deleted after the send");
        let s = stores(format).await;
        let (mut watcher, owed) = read_once_then_owed(&s, &step).await;
        let mut pending = folded_poll(&mut watcher, &step).await;
        assert_eq!(sorted(ids(&pending)), owed.all(), "{step}");
        let rival = super::super::work(&s.dir).await;
        let mid = delete(rival, owed.cards[1].id.clone());
        let ended = watcher.send_slice(&mut pending, taking_then(3, mid)).await;
        assert!(matches!(ended, Ok(Slice::Sent)), "{step}: {ended:?}");
        assert!(pending.is_empty(), "{step}");
        let kept = [owed.said[0].clone(), owed.said[2].clone()];
        let gone = Some(&owed.said[1]);
        serves_on(&s, &mut watcher, &owed, &kept, gone, false, &step).await;
    }
}

/// The same, with the delete landing inside the receipt write: on Legacy as
/// the write reads the board's mark, before its pin; on Compact just before
/// the table stamp, which reads no item, so the gone item may hold a row
/// there. Catches a Legacy write from a folded queue refused whole because
/// its receipt edge points at a node closed since the read.
#[tokio::test]
async fn a_card_deleted_inside_the_write_of_a_folded_queue_leaves_the_serve_running() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}: folded, deleted inside the write");
        let s = stores(format).await;
        let (mut watcher, owed) = read_once_then_owed(&s, &step).await;
        let mut pending = folded_poll(&mut watcher, &step).await;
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
        assert!(matches!(ended, Ok(Slice::Sent)), "{step}: {ended:?}");
        let kept = [owed.said[0].clone(), owed.said[2].clone()];
        let gone = Some(&owed.said[1]);
        let gone_may_hold = format == BoardFormat::Compact;
        serves_on(&s, &mut watcher, &owed, &kept, gone, gone_may_hold, &step).await;
    }
}

/// The reverse order: the middle card is deleted before the poll that folds
/// the three items in, so the fold sees the item written and closed. That
/// item is never queued, the other two go and are recorded, and nothing
/// fails. Catches a fold that queues an item it saw closed, whose receipt
/// write then fails or is refused.
#[tokio::test]
async fn a_card_deleted_before_the_fold_is_never_queued() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}: deleted before the folded poll");
        let s = stores(format).await;
        let (mut watcher, owed) = read_once_then_owed(&s, &step).await;
        delete(Arc::clone(&s.work), owed.cards[1].id.clone()).await;
        let mut pending = folded_poll(&mut watcher, &step).await;
        let kept = [owed.said[0].clone(), owed.said[2].clone()];
        assert_eq!(
            sorted(ids(&pending)),
            sorted(kept.to_vec()),
            "{step}: the gone item is not queued"
        );
        let ended = watcher.send_slice(&mut pending, taking()).await;
        assert!(matches!(ended, Ok(Slice::Sent)), "{step}: {ended:?}");
        assert!(
            !delivered(&s.work, &owed.said[1]).await,
            "{step}: the gone item holds no receipt"
        );
        let gone = Some(&owed.said[1]);
        serves_on(&s, &mut watcher, &owed, &kept, gone, false, &step).await;
    }
}
