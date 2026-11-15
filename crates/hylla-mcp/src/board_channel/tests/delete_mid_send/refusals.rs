//! Receipt-write refusals that name a closed id yet no gone item of the
//! batch, and a gone-item check that cannot be read, on both board-file
//! formats. Each ends the slice with the write's own refusal: only a refusal
//! naming a requested item the store shows closed since the serve's read
//! drops an item.

use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;

use hylla_model::NodeId;
use hylla_storage::{CasDriftCause, StorageError};
use hylla_test_support::board_format::BOARD_FORMATS;
use hylla_work::WorkError;

use super::super::author;
use super::super::cursor_poll::{OTHER, Stores, stores};
use super::{Owed, archive, delivered, hooked, patient, taking};
use crate::board_channel::send_slice::Slice;
use crate::board_channel::{BoardChannelError, ChannelEvent, Watcher};
use crate::testing::{Faulty, ReceiptRefusal};

/// Only a backstop for a slice that writes again for ever; every verdict is
/// the slice's own answer.
const BACKSTOP: Duration = Duration::from_secs(30);

/// `writes` receipt writes refused for `cause`, naming `id`, as a store's
/// write refuses one.
fn drift(id: &NodeId, cause: CasDriftCause, writes: usize) -> ReceiptRefusal {
    let id = id.clone();
    ReceiptRefusal {
        left: writes,
        error: Box::new(move || StorageError::CasDrift {
            id: id.clone(),
            cause,
            detail: "refused by the test".to_owned(),
        }),
    }
}

/// Sends `pending` through a second handle on the board file whose hooks
/// `arm` sets, and returns how the slice ended and that handle's hooks.
async fn send_through(
    s: &Stores,
    watcher: &mut Watcher,
    pending: &mut Vec<ChannelEvent>,
    arm: impl FnOnce(&Faulty),
) -> (Result<Slice, BoardChannelError>, Arc<Faulty>) {
    let (faulty, graph) = hooked(s).await;
    arm(&faulty);
    let real = std::mem::replace(&mut watcher.work, Arc::new(graph));
    let ended = tokio::time::timeout(BACKSTOP, watcher.send_slice(pending, taking()))
        .await
        .expect("the slice ends");
    watcher.work = real;
    (ended, faulty)
}

/// Whether `ended` is the refusal of `id` for `cause`.
fn refused(ended: &Result<Slice, BoardChannelError>, id: &NodeId, cause: CasDriftCause) -> bool {
    matches!(
        ended,
        Err(BoardChannelError::Work(WorkError::Storage(StorageError::CasDrift {
            id: named,
            cause: was,
            ..
        }))) if named == id && *was == cause
    )
}

/// Holds the slice to one receipt write that recorded nothing and held
/// nothing as sent.
async fn nothing_recorded(s: &Stores, watcher: &Watcher, faulty: &Faulty, owed: &Owed, step: &str) {
    assert_eq!(faulty.receipt_writes.load(SeqCst), 1, "{step}: one write");
    for item in &owed.said {
        assert!(
            !delivered(&s.work, item).await,
            "{step}: {item:?} holds none"
        );
        assert!(!watcher.sent.contains(item), "{step}: {item:?} not held");
    }
}

/// Every receipt write is refused as a target that is gone, naming a card
/// archived since the serve's read: closed since then, and no item of the
/// batch. The slice ends with that refusal after one write. Catches a check
/// that drops whatever closed id a refusal names, in the batch or not:
/// dropping an id the batch does not hold changes nothing, so the slice
/// writes again for ever.
#[tokio::test]
async fn a_refusal_naming_a_closed_id_outside_the_batch_ends_the_slice() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}: a closed card outside the batch");
        let s = stores(format).await;
        let owed = Owed::new(&s.work).await;
        let mut watcher = patient(&s);
        let mut pending = watcher.poll().await.expect("poll");
        let outside = owed.cards[1].id.clone();
        archive(Arc::clone(&s.work), outside.clone()).await;
        let (ended, faulty) = send_through(&s, &mut watcher, &mut pending, |faulty| {
            let every = drift(&outside, CasDriftCause::TargetAbsent, usize::MAX);
            *faulty.receipt_refusal.lock().expect("hook") = Some(every);
        })
        .await;
        assert!(
            refused(&ended, &outside, CasDriftCause::TargetAbsent),
            "{step}: {ended:?}"
        );
        nothing_recorded(&s, &watcher, &faulty, &owed, &step).await;
    }
}

/// The receipt write is refused once as a target that is gone, naming a
/// requested item, and the read of what closed since the serve's read is
/// refused. The slice ends with the write's own refusal, not the read's,
/// and records nothing. Catches a slice that takes a check it could not
/// read as leave to record the batch, or that answers with the check's
/// failure in place of the write's.
#[tokio::test]
async fn a_gone_check_that_cannot_be_read_ends_the_slice_with_the_writes_refusal() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}: the closed rows unread");
        let s = stores(format).await;
        let owed = Owed::new(&s.work).await;
        let mut watcher = patient(&s);
        let mut pending = watcher.poll().await.expect("poll");
        let named = owed.said[1].clone();
        let (ended, faulty) = send_through(&s, &mut watcher, &mut pending, |faulty| {
            let once = drift(&named, CasDriftCause::TargetAbsent, 1);
            *faulty.receipt_refusal.lock().expect("hook") = Some(once);
            faulty.refuse_closed_reads.store(true, SeqCst);
        })
        .await;
        assert!(
            refused(&ended, &named, CasDriftCause::TargetAbsent),
            "{step}: {ended:?}"
        );
        assert!(
            faulty.closed_reads_refused.load(SeqCst) >= 1,
            "{step}: the check read was made"
        );
        nothing_recorded(&s, &watcher, &faulty, &owed, &step).await;
    }
}

/// The receipt write is refused once with a cause that is no gone target,
/// naming a requested item edited since the serve's read, so the store shows
/// it closed since then. The slice ends with that refusal and records
/// nothing. The work crate retries its own anchor and snapshot drifts, so a
/// malformed request is a cause that reaches the slice. Catches a check that
/// drops a closed item whatever the cause of the refusal.
#[tokio::test]
async fn a_refusal_for_another_cause_naming_a_closed_item_ends_the_slice() {
    for format in BOARD_FORMATS {
        let step = format!("{format:?}: a malformed write naming an edited item");
        let s = stores(format).await;
        let owed = Owed::new(&s.work).await;
        let mut watcher = patient(&s);
        let mut pending = watcher.poll().await.expect("poll");
        let named = owed.said[1].clone();
        let read = s.work.node(&named).await.expect("the item reads");
        s.work
            .revise(&read, author(OTHER), "says it again")
            .await
            .expect("the item is edited");
        let (ended, faulty) = send_through(&s, &mut watcher, &mut pending, |faulty| {
            let once = drift(&named, CasDriftCause::MalformedIntent, 1);
            *faulty.receipt_refusal.lock().expect("hook") = Some(once);
        })
        .await;
        assert!(
            refused(&ended, &named, CasDriftCause::MalformedIntent),
            "{step}: {ended:?}"
        );
        nothing_recorded(&s, &watcher, &faulty, &owed, &step).await;
    }
}
